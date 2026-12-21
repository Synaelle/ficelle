# Privacy

Ficelle has no analytics, tracking or crash reports. Requests carry no account, note or device details, though sites see your network address.

## The apps

- Updates come from GitHub releases, checked on unlock and every few hours. An update downloads only when you ask for it.
- The usual fonts come with the app. Three others download once, only if you pick them in Settings. They are OpenDyslexic, Ubuntu and JetBrains Mono, from ficelle.synaelle.com, else jsDelivr.
- An error can be copied as a report to mail to me. Nothing is sent on its own, and the window shows what it holds.

## Sync

Local sync talks only to paired devices on your network, encrypted, and announces a random name there. On Linux open TCP 47821 and UDP 5353.

Server sync talks only to your server. It sees your username, device names and sync times, and logs sign-ins with network addresses for 365 days by default. Without end-to-end encryption, whoever runs it can read your notes. With it, the server sees only their number, sizes and change times.

## The web version

Notes stay in the browser, encrypted once you set a password, and never reach the server, which logs no visits and sets no cookies. Cloudflare carries the traffic. Clearing site data deletes the notes. Safari may delete them after a week without a visit unless the site is on the Home Screen.

## On your devices

Notes, files and backups are encrypted once you turn on encryption in Settings, Security. Markdown exports never are.

A daily backup goes to your Documents folder, or the phone's backup folder, from the first start. Turn it off in Settings, Data and backups.

## Servers

A server checks ficelle.synaelle.com daily for new releases unless its admin turns that off.
