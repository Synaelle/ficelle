// SPDX-License-Identifier: AGPL-3.0-or-later

//! Two or three nodes in one process, on loopback, each with a vault of its
//! own in a scratch folder.

use std::net::TcpStream;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_core::blobs::{BlobStore, sha256_hex};
use app_core::clock::{Clock as _, DAY, SystemClock, Timestamp};
use app_core::store::{NewNote, NoteChange, Store};

use crate::session::{Hello, clock_off, mismatch};
use crate::wire::{self, Incoming, Msg};
use crate::{Error, Host, Live, Me, Node, channel};

struct TestHost {
    vault: Mutex<(Store, BlobStore)>,
    changed: AtomicU32,
    files: AtomicU32,
    /// Clock checks passed.
    agreed: AtomicU32,
    /// Added to the wall clock, as on a device whose clock is wrong.
    skew: AtomicI64,
    name: String,
    _dir: tempfile::TempDir,
}

impl TestHost {
    fn new(name: &str) -> Arc<Self> {
        let dir = tempfile::tempdir().unwrap();
        let conn = app_core::db::open(&dir.path().join("vault.db"), None).unwrap();
        let blobs = BlobStore::new(dir.path().join("blobs"), None);
        Arc::new(Self {
            vault: Mutex::new((Store::new(conn), blobs)),
            changed: AtomicU32::new(0),
            files: AtomicU32::new(0),
            agreed: AtomicU32::new(0),
            skew: AtomicI64::new(0),
            name: name.to_owned(),
            _dir: dir,
        })
    }

    fn s<T>(&self, f: impl FnOnce(&mut Store, &BlobStore) -> T) -> T {
        let mut vault = self.vault.lock().unwrap();
        let (store, blobs) = &mut *vault;
        f(store, blobs)
    }
}

impl Host for TestHost {
    fn with<T>(
        &self,
        f: impl FnOnce(&mut Store, &BlobStore) -> app_core::Result<T>,
    ) -> Option<app_core::Result<T>> {
        Some(self.s(f))
    }
    fn changed(&self) {
        self.changed.fetch_add(1, Ordering::SeqCst);
    }
    fn files_arrived(&self) {
        self.files.fetch_add(1, Ordering::SeqCst);
    }
    fn status_changed(&self) {}
    fn fetch_up_to(&self) -> u64 {
        25 * 1024 * 1024
    }
    fn default_name(&self) -> String {
        self.name.clone()
    }
    fn clock_agreed(&self) {
        self.agreed.fetch_add(1, Ordering::SeqCst);
    }
    fn now(&self) -> Timestamp {
        SystemClock.now() + self.skew.load(Ordering::SeqCst)
    }
}

fn node(name: &str) -> (Node<TestHost>, Arc<TestHost>) {
    let host = TestHost::new(name);
    let me = Me {
        platform: "linux".into(),
        version: "0.6.0-test".into(),
    };
    // port 0: any free one, the tests find it in the status
    // Windows asks whoever is at the computer whether a program may listen on
    // the network, which discovery does
    let service = if cfg!(windows) {
        ""
    } else {
        "_ficelle-test._tcp.local."
    };
    let node = Node::with_port(host.clone(), me, service, 0);
    node.set_wanted(true);
    (node, host)
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out: {what}");
}

fn address(node: &Node<TestHost>) -> String {
    format!("127.0.0.1:{}", node.status().port.expect("listening"))
}

fn note(host: &TestHost, title: &str, body: &str) -> app_core::id::NoteId {
    host.s(|s, _| {
        s.create_note(&NewNote {
            title: title.into(),
            body: body.into(),
            ..NewNote::default()
        })
    })
    .unwrap()
    .id
}

fn has_note(host: &TestHost, title: &str) -> bool {
    host.s(|s, _| s.search(title, 5))
        .unwrap()
        .iter()
        .any(|n| n.title == title)
}

#[test]
fn pairing_by_address_then_notes_and_files_go_both_ways() {
    let (a, ha) = node("Desktop");
    let (b, hb) = node("Phone");
    note(&ha, "Garden plan", "tomatoes along the fence");
    let bytes = b"a small scan".to_vec();
    let sha = sha256_hex(&bytes);
    ha.s(|s, blobs| {
        blobs.put(&bytes)?;
        let receipt = s.create_note(&NewNote {
            title: "Receipt".into(),
            body: "scan attached".into(),
            ..NewNote::default()
        })?;
        s.add_attachment(receipt.id, "scan.pdf", "application/pdf", 12, &sha)
    })
    .unwrap();

    let shown = a.start_pairing().unwrap();
    assert_eq!(shown.code.len(), 6);
    let name = b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    assert_eq!(name, "Desktop");
    until("a shows it paired", || {
        a.status().pairing.and_then(|p| p.paired).as_deref() == Some("Phone")
    });
    until("b has a's notes", || has_note(&hb, "Garden plan"));
    until("b has the file", || {
        hb.s(|_, blobs| blobs.has(&sha)).unwrap()
    });
    assert!(hb.changed.load(Ordering::SeqCst) > 0);

    // both pinned the other
    let keys = |h: &TestHost| h.s(|s, _| s.peer_devices()).unwrap();
    assert_eq!(keys(&ha).len(), 1);
    assert_eq!(keys(&hb)[0].name, "Desktop");
    assert_eq!(a.last_paired(), a.status().live.keys().next().cloned());

    // a write on b reaches a while both stay connected, by itself
    let id = note(&hb, "From the phone", "typed on the bus");
    until("a has b's note", || has_note(&ha, "From the phone"));
    ha.s(|s, _| {
        s.update_note(
            id,
            NoteChange {
                body: Some("typed on the bus, then edited at home".into()),
                ..NoteChange::default()
            },
        )
    })
    .unwrap();
    until("b has a's edit", || {
        hb.s(|s, _| s.note(id)).unwrap().body.contains("at home")
    });
    until("both say synced", || {
        let synced = |n: &Node<TestHost>| n.status().live.values().any(|l| *l == Live::Synced);
        synced(&a) && synced(&b)
    });

    // b goes away, a writes, b comes back: a new connection, by key
    b.set_wanted(false);
    until("b stopped", || !b.status().running);
    note(&ha, "Written while away", "the phone was asleep");
    b.set_wanted(true);
    until("b caught up after coming back", || {
        has_note(&hb, "Written while away")
    });
}

#[test]
fn three_wrong_codes_and_the_code_is_gone() {
    let (a, _ha) = node("Desktop");
    let (b, _hb) = node("Phone");
    let shown = a.start_pairing().unwrap();
    assert!(!shown.reached);
    let wrong = if shown.code == "000000" {
        "111111"
    } else {
        "000000"
    };
    b.pair_with_code(wrong, Some(&address(&a))).unwrap_err();
    assert!(a.status().pairing.is_some_and(|p| p.reached));
    for _ in 0..2 {
        let err = b.pair_with_code(wrong, Some(&address(&a))).unwrap_err();
        assert!(matches!(err, Error::WrongCode), "{err}");
    }
    until("the code is gone", || {
        a.status().pairing.and_then(|p| p.failed) == Some("tooManyTries")
    });
    // even the right one does not work now
    assert!(b.pair_with_code(&shown.code, Some(&address(&a))).is_err());
}

#[test]
fn wrong_codes_sent_at_once_still_get_three_tries() {
    let (a, _ha) = node("Desktop");
    let shown = a.start_pairing().unwrap();
    let wrong = if shown.code == "000000" {
        "111111"
    } else {
        "000000"
    };
    let tryers: Vec<_> = (0..8).map(|i| node(&format!("Phone {i}"))).collect();
    std::thread::scope(|scope| {
        for (b, _) in &tryers {
            scope.spawn(|| b.pair_with_code(wrong, Some(&address(&a))));
        }
    });
    // the ones arriving while a try is checked are turned away unchecked
    let checked = a.shared.codes_checked();
    assert!(checked <= 3, "{checked} codes were checked");
}

#[test]
fn a_device_not_paired_gets_nothing() {
    let (a, ha) = node("Desktop");
    let (b, _hb) = node("Phone");
    note(&ha, "Private", "not for strangers");
    // a and b pair, so a listens
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    // a stranger with a key of its own dials in, even knowing a's key
    let stranger = channel::new_secret().unwrap();
    let a_key = channel::public_key(&ha.s(|s, _| s.peer_secret()).unwrap().unwrap()).unwrap();
    let stream = TcpStream::connect(address(&a)).unwrap();
    assert!(
        channel::dial_sync(stream, &stranger, &a_key).is_err(),
        "a answered a stranger"
    );
    // and one that does not know a's key gets nothing back either
    let stream = TcpStream::connect(address(&a)).unwrap();
    let guess = channel::public_key(&channel::new_secret().unwrap()).unwrap();
    assert!(channel::dial_sync(stream, &stranger, &guess).is_err());
    assert_eq!(ha.s(|s, _| s.peer_devices()).unwrap().len(), 1);
}

#[test]
fn pairing_is_refused_while_a_server_is_linked() {
    let (a, ha) = node("Desktop");
    ha.s(|s, _| {
        s.sync_set_link(&app_core::store::NewLink {
            server: "https://notes.example.org".into(),
            account_id: "account".into(),
            username: "sam".into(),
            kind: app_protocol::e2ee::AccountKind::Standard,
            master_key: None,
            device_id: "device".into(),
            tokens: app_core::store::Tokens {
                access: "a".into(),
                access_expires_at: 0,
                refresh: "r".into(),
                refresh_expires_at: 0,
            },
        })
    })
    .unwrap();
    assert!(a.start_pairing().is_err());
    assert!(a.pair_with_code("123456", Some("127.0.0.1:9")).is_err());
}

#[test]
fn devices_on_different_data_formats_say_who_updates() {
    let hello = |format, protocol| Hello {
        port: None,
        name: "Other".into(),
        platform: "linux".into(),
        version: "9.9.9".into(),
        min_protocol: 1,
        protocol,
        format,
        time: None,
        asked: (0, 0),
    };
    let now = app_protocol::local::DATA_FORMAT;
    assert_eq!(mismatch(&hello(now, app_protocol::local::PROTOCOL)), None);
    assert!(matches!(
        mismatch(&hello(now + 1, app_protocol::local::PROTOCOL)),
        Some(Live::UpdateThis { .. })
    ));
    assert!(matches!(
        mismatch(&hello(now - 1, app_protocol::local::PROTOCOL)),
        Some(Live::NeedsUpdate { .. })
    ));
}

#[test]
fn a_large_message_crosses_in_many_frames() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let sa = channel::new_secret().unwrap();
    let sb = channel::new_secret().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut first = [0u8; 1];
        std::io::Read::read_exact(&mut stream, &mut first).unwrap();
        let mut ch = channel::answer_sync(stream, &sb, |_| true).unwrap();
        ch.recv().unwrap()
    });
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut ch = channel::dial_sync(stream, &sa, &channel::public_key(&sb).unwrap()).unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    ch.send(&big).unwrap();
    assert_eq!(server.join().unwrap(), big);
}

/// A node that never uses discovery, on a port of its own that stays the
/// same when it starts again.
fn hidden_node(name: &str) -> (Node<TestHost>, Arc<TestHost>) {
    let host = TestHost::new(name);
    let me = Me {
        platform: "linux".into(),
        version: "0.6.0-test".into(),
    };
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let node = Node::with_port(host.clone(), me, "", port);
    node.set_wanted(true);
    (node, host)
}

fn kept_address(host: &TestHost) -> Option<String> {
    host.s(|s, _| s.peer_devices()).unwrap()[0].address.clone()
}

#[test]
fn a_device_discovery_cannot_see_is_reached_at_the_address_it_answered_on() {
    let (a, ha) = hidden_node("Desktop");
    let (b, hb) = hidden_node("Laptop");
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    // b dialled a: a learned b's address from b's hello, with the port b
    // listens on. Not always the one picked for it: that one was free when
    // picked, and another test may have taken it before b started
    until("a kept b's address", || {
        kept_address(&ha) == b.status().port.map(|port| format!("127.0.0.1:{port}"))
    });
    // b's own way back to a is broken, so only a dialling b can join them
    let b_view_of_a = hb.s(|s, _| s.peer_devices()).unwrap()[0].clone();
    hb.s(|s, _| {
        s.peer_seen(
            &b_view_of_a.key,
            &b_view_of_a.name,
            &b_view_of_a.platform,
            &b_view_of_a.version,
            Some("127.0.0.1:1"),
            false,
        )
    })
    .unwrap();
    a.set_wanted(false);
    until("a stopped", || !a.status().running);
    let id = note(&ha, "Written while apart", "no multicast here");
    a.set_wanted(true);
    until("b has a's note, a having dialled b", || {
        has_note(&hb, "Written while apart")
    });
    assert!(hb.s(|s, _| s.note(id)).is_ok());
}

#[test]
fn a_device_out_of_reach_the_way_a_firewall_does_it_shows_after_a_minute() {
    let (a, ha) = node("Desktop");
    let laptop = [7u8; 32];
    let phone = [8u8; 32];
    ha.s(|s, _| {
        s.peer_pair(&laptop, "Work laptop", "linux", "0.6.0")?;
        s.peer_pair(&phone, "Pixel 8", "android", "0.6.0")
    })
    .unwrap();
    // running, as it is while it dials them
    a.refresh();
    until("a runs", || a.status().running);
    let shared = &a.shared;
    let kept: std::net::SocketAddr = "192.0.2.1:47822".parse().unwrap();
    let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    let silent = std::io::Error::from(std::io::ErrorKind::TimedOut);
    // refused at a kept address: the app is just closed there
    shared.failed_like_a_firewall(kept, laptop, &refused);
    assert!(!shared.unreachable_for(laptop, Duration::ZERO));
    // a phone that does not answer at a kept address is in a pocket
    shared.failed_like_a_firewall(kept, phone, &silent);
    assert!(!shared.unreachable_for(phone, Duration::ZERO));
    // no answer at all from a computer: a firewall dropping the connection
    shared.failed_like_a_firewall(kept, laptop, &silent);
    assert!(a.status().blocked.is_empty(), "not before a minute");
    assert!(shared.unreachable_for(laptop, crate::node::BLOCKED_AFTER));
    assert_eq!(a.status().blocked, vec!["07".repeat(32)]);
    // the phone announced by discovery but refusing: the app is open there
    let announced: std::net::SocketAddr = "192.0.2.2:47822".parse().unwrap();
    shared.announce(announced);
    shared.failed_like_a_firewall(announced, phone, &refused);
    assert!(shared.unreachable_for(phone, crate::node::BLOCKED_AFTER));
    assert_eq!(a.status().blocked.len(), 2);
    // forgetting a device takes its hint away
    ha.s(|s, _| s.peer_forget(&phone)).unwrap();
    a.forget(&phone);
    assert_eq!(a.status().blocked.len(), 1);
}

type Device = (Node<TestHost>, Arc<TestHost>);

/// Two nodes without discovery, paired, `b` having dialled `a`.
fn paired() -> (Device, Device) {
    let (a, ha) = hidden_node("Desktop");
    let (b, hb) = hidden_node("Phone");
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    until("both say synced", || {
        let synced = |n: &Node<TestHost>| n.status().live.values().any(|l| *l == Live::Synced);
        synced(&a) && synced(&b)
    });
    ((a, ha), (b, hb))
}

fn body(host: &TestHost, id: app_core::id::NoteId) -> String {
    host.s(|s, _| s.note(id)).map_or_default(|n| n.body)
}

fn edit(host: &TestHost, id: app_core::id::NoteId, body: &str) {
    host.s(|s, _| {
        s.update_note(
            id,
            NoteChange {
                body: Some(body.into()),
                ..NoteChange::default()
            },
        )
    })
    .unwrap();
}

#[test]
fn the_first_change_ever_made_on_a_device_reaches_the_other_by_itself() {
    let ((_a, ha), (_b, hb)) = paired();
    // every note so far was written on a: b never changed anything
    let id = note(&ha, "Shopping", "milk");
    until("b has the note", || has_note(&hb, "Shopping"));
    assert_eq!(hb.s(|s, _| s.peer_write_mark()).unwrap(), None);
    edit(&hb, id, "milk, bread");
    until("a has b's first edit, a doing nothing", || {
        body(&ha, id) == "milk, bread"
    });
    // and it goes on both ways, each change told once to the app
    let told = ha.changed.load(Ordering::SeqCst);
    edit(&hb, id, "milk, bread, eggs");
    until("a has b's second edit", || {
        body(&ha, id) == "milk, bread, eggs"
    });
    edit(&ha, id, "milk, bread, eggs, salt");
    until("b has a's edit", || {
        body(&hb, id) == "milk, bread, eggs, salt"
    });
    assert_eq!(ha.changed.load(Ordering::SeqCst), told + 1);
}

#[test]
fn a_change_taken_in_does_not_come_back_and_nothing_runs_when_idle() {
    let ((a, ha), (b, hb)) = paired();
    // a round ends on a once it notes the time, after taking changes in
    let synced_at = |h: &TestHost| h.s(|s, _| s.peer_devices()).unwrap()[0].last_sync_at;
    let paired_at = synced_at(&ha);
    let id = note(&ha, "Shopping", "milk");
    until("b has the note", || has_note(&hb, "Shopping"));
    until("a ended its round", || synced_at(&ha) != paired_at);
    let noted_at = synced_at(&ha);
    edit(&hb, id, "milk, bread");
    until("a has b's edit", || body(&ha, id) == "milk, bread");
    until("a ended the round of b's edit", || {
        synced_at(&ha) != noted_at
    });
    let before = (
        ha.changed.load(Ordering::SeqCst),
        hb.changed.load(Ordering::SeqCst),
        ha.s(|s, _| s.peer_write_mark()).unwrap(),
        hb.s(|s, _| s.peer_write_mark()).unwrap(),
    );
    // a round would note a later time
    let rounds = (synced_at(&ha), synced_at(&hb));
    std::thread::sleep(Duration::from_secs(3));
    let after = (
        ha.changed.load(Ordering::SeqCst),
        hb.changed.load(Ordering::SeqCst),
        ha.s(|s, _| s.peer_write_mark()).unwrap(),
        hb.s(|s, _| s.peer_write_mark()).unwrap(),
    );
    assert_eq!(before, after, "something went on while idle");
    assert_eq!(
        rounds,
        (synced_at(&ha), synced_at(&hb)),
        "a round while idle"
    );
    let synced = |n: &Node<TestHost>| n.status().live.values().all(|l| *l == Live::Synced);
    assert!(synced(&a) && synced(&b));
}

#[test]
fn edits_made_on_both_devices_at_once_merge_on_both() {
    let ((_a, ha), (_b, hb)) = paired();
    let id = note(&ha, "Trip", "Pack light.\n\nLeave on Monday.");
    until("b has the note", || has_note(&hb, "Trip"));
    edit(&ha, id, "Pack light, and a raincoat.\n\nLeave on Monday.");
    edit(&hb, id, "Pack light.\n\nLeave on Monday at seven.");
    let merged = "Pack light, and a raincoat.\n\nLeave on Monday at seven.";
    until("both hold both edits", || {
        body(&ha, id) == merged && body(&hb, id) == merged
    });
}

#[test]
fn a_change_reaches_a_device_that_only_a_third_one_connects_to() {
    let (a, ha) = hidden_node("Desktop");
    let (b, hb) = hidden_node("Laptop");
    let (c, hc) = hidden_node("Phone");
    // b pairs with a, then c with b: without discovery a and c learn of
    // each other but have no address to meet at
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    let shown = b.start_pairing().unwrap();
    c.pair_with_code(&shown.code, Some(&address(&b))).unwrap();
    let id = note(&ha, "Shopping", "milk");
    until("c has a's note through b", || has_note(&hc, "Shopping"));
    edit(&hc, id, "milk, bread");
    until("a has c's edit through b", || {
        body(&ha, id) == "milk, bread"
    });
    assert_eq!(body(&hb, id), "milk, bread");
}

#[test]
fn a_device_paired_later_is_learned_of_and_reached_without_the_one_between() {
    let (a, ha) = hidden_node("Desktop");
    let (b, hb) = hidden_node("Laptop");
    let (c, hc) = hidden_node("Phone");
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    until("a and b synced", || {
        a.status().live.values().any(|l| *l == Live::Synced)
    });
    // c pairs with b only, while a and b are already connected
    let shown = b.start_pairing().unwrap();
    c.pair_with_code(&shown.code, Some(&address(&b))).unwrap();
    let knows = |h: &TestHost, name: &str| {
        h.s(|s, _| s.peer_devices())
            .unwrap()
            .iter()
            .any(|d| d.name == name && d.active())
    };
    until("a learns of c through b", || knows(&ha, "Phone"));
    until("c learns of a through b", || knows(&hc, "Desktop"));
    until("a and c connect", || {
        a.status().live.len() == 2 && c.status().live.len() == 2
    });
    // the one between goes away: a and c go on by themselves
    b.set_wanted(false);
    until("b stopped", || !b.status().running);
    let id = note(&ha, "Shopping", "milk");
    until("c has a's note without b", || has_note(&hc, "Shopping"));
    edit(&hc, id, "milk, bread");
    until("a has c's edit without b", || {
        body(&ha, id) == "milk, bread"
    });
    assert!(!has_note(&hb, "Shopping"));
    // a device forgotten on one is forgotten by all it is connected to
    let c_key = hc.s(|s, _| s.peer_secret()).unwrap().unwrap();
    let c_key = channel::public_key(&c_key).unwrap();
    ha.s(|s, _| s.peer_forget(&c_key)).unwrap();
    a.forget(&c_key);
    b.set_wanted(true);
    until("b hears c was forgotten", || !knows(&hb, "Phone"));
}

/// Pairs `node` with a phone made by hand, whose key sorts after the
/// node's own: of two connections the phone dials, the node keeps the
/// first. The phone's secret.
fn pair_by_hand(node: &Node<TestHost>, host: &TestHost) -> [u8; 32] {
    // showing a code makes the node's own key
    node.start_pairing().unwrap();
    node.cancel_pairing();
    let own = channel::public_key(&host.s(|s, _| s.peer_secret()).unwrap().unwrap()).unwrap();
    let (secret, key) = loop {
        let secret = channel::new_secret().unwrap();
        let key = channel::public_key(&secret).unwrap();
        if key > own {
            break (secret, key);
        }
    };
    host.s(|s, _| s.peer_pair(&key, "Phone", "android", "0.6.0-test"))
        .unwrap();
    node.refresh();
    until("the node runs", || node.status().running);
    secret
}

/// A paired device made by hand: dials `node` and says hello, as the
/// app does, then is whatever the test makes of the channel.
fn dial_by_hand(node: &Node<TestHost>, host: &TestHost, secret: &[u8; 32]) -> channel::Channel {
    let key = channel::public_key(&host.s(|s, _| s.peer_secret()).unwrap().unwrap()).unwrap();
    let stream = TcpStream::connect(address(node)).unwrap();
    let mut ch = channel::dial_sync(stream, secret, &key).unwrap();
    ch.send(&wire::encode(&Msg::Hello {
        name: "Phone".into(),
        platform: "android".into(),
        version: "0.6.0-test".into(),
        min_protocol: app_protocol::local::MIN_PROTOCOL,
        protocol: app_protocol::local::PROTOCOL,
        format: app_protocol::local::DATA_FORMAT,
        port: None,
        time: None,
    }))
    .unwrap();
    ch
}

/// Whether the node goes on talking on this connection: it sends its
/// devices, and answers a ping.
fn answers(ch: &mut channel::Channel) -> bool {
    if ch.send(&wire::encode(&Msg::Ping)).is_err() {
        return false;
    }
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        match ch.poll() {
            Ok(Some(message)) => {
                if matches!(wire::decode(&message), Ok(Incoming::Msg(Msg::Pong))) {
                    return true;
                }
            }
            Ok(None) => {}
            Err(_) => return false,
        }
    }
    false
}

#[test]
fn a_connection_that_died_without_a_word_gives_way_when_the_device_dials_again() {
    let (a, ha) = node("Desktop");
    let secret = pair_by_hand(&a, &ha);
    // the first connection goes silent, as when the phone leaves the
    // network: it stays open and never reads or answers again
    let silent = dial_by_hand(&a, &ha, &secret);
    until("a has a session with the phone", || {
        !a.status().live.is_empty()
    });
    // the phone is back and dials again: turned away at first, then let in
    // once the old connection failed to answer
    until("a talks to the phone on a new connection", || {
        answers(&mut dial_by_hand(&a, &ha, &secret))
    });
    drop(silent);
}

#[test]
fn a_connection_that_still_answers_is_kept_when_the_device_dials_twice() {
    let (a, ha) = node("Desktop");
    let secret = pair_by_hand(&a, &ha);
    let mut first = dial_by_hand(&a, &ha, &secret);
    assert!(answers(&mut first));
    // quiet for a while, as two devices with nothing to say are
    std::thread::sleep(Duration::from_secs(6));
    // a second one is turned away, and the first is asked whether it is
    // still there
    let mut second = dial_by_hand(&a, &ha, &secret);
    assert!(!answers(&mut second));
    until("a asks the first connection", || {
        matches!(
            first.poll().map(|m| m.map(|m| wire::decode(&m))),
            Ok(Some(Ok(Incoming::Msg(Msg::Ping))))
        )
    });
    first.send(&wire::encode(&Msg::Pong)).unwrap();
    // it said so, and stays past the time it had to answer
    std::thread::sleep(Duration::from_secs(6));
    assert!(answers(&mut first), "the live connection was dropped");
}

#[test]
fn a_first_sync_of_many_notes_brings_them_all() {
    let (a, ha) = hidden_node("Desktop");
    let (b, hb) = hidden_node("Phone");
    for i in 0..150 {
        note(
            &ha,
            &format!("Note {i}"),
            &format!("text {i} ").repeat(if i == 9 { 90_000 } else { 9 }),
        );
    }
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    let count = |h: &TestHost| {
        let all = h.s(|s, _| {
            s.list_notes(
                app_core::model::NoteScope::All,
                app_core::model::NoteSort::TitleAsc,
            )
        });
        all.unwrap().len()
    };
    until("b has them all", || count(&hb) == 150);
    let long = hb.s(|s, _| s.search("Note 9", 200)).unwrap();
    assert!(long.iter().any(|hit| hit.title == "Note 9"));
}

#[test]
fn a_file_no_device_has_is_told_at_once() {
    let ((a, ha), (b, hb)) = paired();
    let bytes = b"a scan kept elsewhere".to_vec();
    let sha = sha256_hex(&bytes);
    assert!(b.want(&sha), "a is connected");
    let asked = Instant::now();
    until("a says it has none", || !b.awaits(&sha));
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert!(!hb.s(|_, blobs| blobs.has(&sha)).unwrap());

    // once a has it, asking again brings it
    ha.s(|_, blobs| blobs.put(&bytes)).unwrap();
    assert!(b.want(&sha));
    until("the answer", || !b.awaits(&sha));
    assert!(hb.s(|_, blobs| blobs.has(&sha)).unwrap());

    // a device that goes away is not waited for
    a.set_wanted(false);
    until("a is gone", || !b.want(&sha));
    assert!(!b.awaits(&sha));
}

#[test]
fn a_forgotten_device_hears_it_and_forgets_back_instead_of_blaming_a_firewall() {
    let (a, ha) = node("Desktop");
    let (b, hb) = node("Tablet");
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    until("a and b synced", || {
        a.status().live.values().any(|l| *l == Live::Synced)
    });
    let b_key = channel::public_key(&hb.s(|s, _| s.peer_secret()).unwrap().unwrap()).unwrap();
    ha.s(|s, _| s.peer_forget(&b_key)).unwrap();
    a.forget(&b_key);
    let active = |h: &TestHost, name: &str| {
        h.s(|s, _| s.peer_devices())
            .unwrap()
            .iter()
            .any(|d| d.name == name && d.active())
    };
    until("b is told and forgets a too", || !active(&hb, "Desktop"));
    let status = b.status();
    assert_eq!(status.forgotten_by, vec!["Desktop".to_owned()]);
    assert!(status.blocked.is_empty(), "no firewall advice");

    // paired again, the notice goes
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    until("b knows a again", || active(&hb, "Desktop"));
    assert!(b.status().forgotten_by.is_empty());
}

#[test]
fn hellos_tell_clocks_apart_only_past_the_tolerance() {
    let hello = |time| Hello {
        port: None,
        name: "Other".into(),
        platform: "linux".into(),
        version: "0.6.3".into(),
        min_protocol: 1,
        protocol: 1,
        format: 1,
        time,
        asked: (1_000_000_000_000, 1_000_000_000_050),
    };
    assert_eq!(clock_off(&hello(Some(1_000_000_000_020))), None);
    assert_eq!(
        clock_off(&hello(Some(1_000_000_000_000 + 5 * 60_000))),
        None
    );
    assert_eq!(
        clock_off(&hello(Some(1_000_000_000_000 - 31 * DAY))),
        Some(31 * DAY)
    );
    assert_eq!(clock_off(&hello(Some(1_000_000_000_050 + DAY))), Some(-DAY));
    // an older device says no time: nothing to check
    assert_eq!(clock_off(&hello(None)), None);
    let old = br#"{"t":"hello","name":"Phone","platform":"android","version":"0.6.3","minProtocol":1,"protocol":1,"format":1,"port":null}"#;
    let mut message = vec![0];
    message.extend_from_slice(old);
    assert!(matches!(
        wire::decode(&message),
        Ok(Incoming::Msg(Msg::Hello { time: None, .. }))
    ));
}

#[test]
fn devices_whose_clocks_disagree_do_not_sync_until_set_right() {
    let (a, ha) = hidden_node("Desktop");
    let (b, hb) = hidden_node("Phone");
    note(&ha, "Garden plan", "tomatoes along the fence");
    // a month ahead, as a phone whose date was set by hand
    hb.skew.store(31 * DAY, Ordering::SeqCst);
    let shown = a.start_pairing().unwrap();
    b.pair_with_code(&shown.code, Some(&address(&a))).unwrap();
    let clock_off = |n: &Node<TestHost>| {
        n.status().live.values().find_map(|l| match l {
            Live::ClockOff { by } => Some(*by),
            _ => None,
        })
    };
    until("both say the clocks differ", || {
        clock_off(&a).is_some() && clock_off(&b).is_some()
    });
    let (on_a, on_b) = (clock_off(&a).unwrap(), clock_off(&b).unwrap());
    assert!((on_a + 31 * DAY).abs() < 60_000, "{on_a}");
    assert!((on_b - 31 * DAY).abs() < 60_000, "{on_b}");
    std::thread::sleep(Duration::from_secs(1));
    assert!(!has_note(&hb, "Garden plan"), "nothing crossed");
    assert_eq!(ha.agreed.load(Ordering::SeqCst), 0);
    assert_eq!(hb.agreed.load(Ordering::SeqCst), 0);

    // the date set right, the next try syncs
    hb.skew.store(0, Ordering::SeqCst);
    b.sync_now();
    until("b has a's note", || has_note(&hb, "Garden plan"));
    until("both say synced", || {
        let synced = |n: &Node<TestHost>| n.status().live.values().any(|l| *l == Live::Synced);
        synced(&a) && synced(&b)
    });
    assert!(ha.agreed.load(Ordering::SeqCst) > 0);
    assert!(hb.agreed.load(Ordering::SeqCst) > 0);
}

#[test]
fn a_device_saying_no_time_in_its_hello_still_syncs() {
    let (a, ha) = node("Desktop");
    note(&ha, "Garden plan", "tomatoes along the fence");
    let secret = pair_by_hand(&a, &ha);
    // an older app: its hello has no time
    let mut ch = dial_by_hand(&a, &ha, &secret);
    match wire::decode(&ch.recv().unwrap()).unwrap() {
        Incoming::Msg(Msg::Hello { time, .. }) => assert!(time.is_some()),
        _ => panic!("no hello"),
    }
    ch.send(&wire::encode(&Msg::Versions {
        docs: Vec::new(),
        answer: false,
    }))
    .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let mut changes = 0;
    while Instant::now() < end {
        if let Some(message) = ch.poll().unwrap()
            && let Incoming::Msg(Msg::Changes { docs, last }) = wire::decode(&message).unwrap()
        {
            changes += docs.len();
            if last {
                break;
            }
        }
    }
    assert!(changes > 0, "the notes went to the older device");
    // nothing was checked, so nothing waiting on the clock goes ahead
    assert_eq!(ha.agreed.load(Ordering::SeqCst), 0);
}
