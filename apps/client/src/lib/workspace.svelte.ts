// SPDX-License-Identifier: AGPL-3.0-or-later
// What the main screen shows: tags, the note list for the current
// scope, search results and the open note. Components read these fields and
// call the methods, all storage goes through the backend.

import {
  backend,
  type Id,
  type Note,
  type NoteChange,
  type NoteConflict,
  type Resolution,
  type NoteSummary,
  type Scope,
  type SearchHit,
  type Tag,
  type TagColor,
} from './backend'
import { writeTextFile } from '@tauri-apps/plugin-fs'
import { download } from './download'
import { errorKind, namedError, shownError, type ShownError } from './errors'
import { t } from './i18n.svelte'
import { isMarkdownFile, parseMarkdownFile, placeTags } from './importing'
import { noteName } from './noteRow'
import { pickToSave } from './pick'
import { PHONE, WEB } from './platform'
import { prefs } from './prefs.svelte'
import { toasts } from './toast.svelte'
import { focusNoteWindow, openNoteWindow, showingNote } from './windows'

/** The notes in no folder: the view the app opens on, and the one it goes
 * back to when a filter is turned off or goes away. */
export const UNFILED: Scope = { kind: 'untagged' }

/** What makes two tag names one tag. */
export const tagKey = (name: string) => name.toLowerCase()

/** How many tags hold this one. */
const tagDepth = (name: string) => name.split('/').length - 1

/** `name` is `under` or one of the tags it holds. */
export const tagWithin = (name: string, under: string) =>
  tagKey(name) === tagKey(under) || tagKey(name).startsWith(`${tagKey(under)}/`)

/** Puts a dragged note in a folder, null for none. */
export function moveNote(id: Id, folder: string | null) {
  void workspace.moveNote(id, folder).catch((err) => workspace.report(err, 'MOVE'))
}

/** Moves a dragged tag inside another, or to the top with `into` empty. A
 * tag dropped on itself or inside itself stays where it is. */
export function moveTag(name: string, into: string) {
  const tag = workspace.tags.find((t) => tagKey(t.name) === tagKey(name))
  if (!tag || (into && tagWithin(into, name))) return
  const leaf = name.slice(name.lastIndexOf('/') + 1)
  const target = into ? `${into}/${leaf}` : leaf
  if (tagKey(target) === tagKey(name)) return
  void workspace.renameTag(tag.id, target).catch((err) => workspace.report(err, 'TAG'))
}

/** Wait after the last keystroke before saving. A pause between words is
 * shorter, a pause to think is longer: one save per thought, not per word. */
const SAVE_DELAY_MS = 1000

/** Typing with no such pause is saved this often all the same: the other
 * devices follow it while it goes on, and less is lost if the app stops. */
const SAVE_AT_MOST_MS = 2500

/** A note typed in this recently stays open when another device moves it
 * to the trash: the keys on their way must land somewhere. */
const TYPING_MS = 10_000

/** Wait before trying a save that failed again. */
const RETRY_DELAY_MS = 5000

/** Search results listed at most, each keystroke searches again. One more
 * is asked for, to say when there are more. */
export const SEARCH_LIMIT = 500

class Workspace {
  tags: Tag[] = $state([])
  notes: NoteSummary[] = $state([])
  // every note at first, the list last used when it is remembered
  scope: Scope = $state({ kind: 'all' })
  /** Every attachment shows in place of the note list. */
  files = $state(false)
  query = $state('')
  hits: SearchHit[] | null = $state(null)
  /** The search found more notes than `hits` lists. */
  moreHits = $state(false)
  /** Grows when a note goes to the trash here: the list takes the focus
   * the note's menu or row had. */
  trashed = $state(0)
  current: Note | null = $state(null)
  /** The note just moved to a window of its own: its row stays selected
   * here until another note is shown. */
  inWindow: Id | null = $state(null)
  /** A note just made here, its title takes the caret once shown. */
  fresh: Id | null = $state(null)
  /** What the open note waits for after a sync. */
  conflict: NoteConflict | null = $state(null)
  /** Notes waiting for a decision, marked in lists. */
  conflicted: Id[] = $state([])
  /** Last error to show. */
  error: ShownError | null = $state(null)
  /** A new note is on its way: the open one takes no more typing, which
   * would land in it, not in the new note. */
  making = $state(false)
  /** True while an edit waits to be saved. */
  dirty = $state(false)
  /** The last save failed: the edit waits, tried again, and the note stays
   * open until it is saved. */
  unsaved = $state(false)
  /** The notes links were followed from, the last one on top. Opening a
   * note another way starts again. */
  trail: Id[] = $state([])
  /** Heading the next opened note should scroll to, from a [[Note#Heading]] link. */
  pendingHeading: string | null = null
  /** Grows when the open note's text is replaced (an older version brought
   * back), the editor then starts again from `current`. */
  revision = $state(0)

  private pending: NoteChange = {}
  /** The stored text the editor's text derives from. Sent with each save,
   * so an edit made elsewhere in the meantime is merged, not overwritten. */
  private base: { title: string; body: string } | null = null
  private timer: ReturnType<typeof setTimeout> | undefined
  /** When the edit waiting to be saved began. */
  private editedSince: number | null = null
  /** When the open note was last typed in. */
  private editedAt = 0
  /** Grows when a save starts and when it ends. */
  private saves = 0
  /** The save on its way to the store, one at a time. */
  private saving: Promise<void> | null = null
  /** Grows with each search asked for. */
  private searches = 0
  /** Changes from another device are being taken in, and more came since. */
  private following = false
  private followAgain = false

  async load() {
    await Promise.all([this.refreshTagsAndNotes(), this.refreshConflicts()])
  }

  /** The note open when the app last closed, when the setting asks for it
   * and the note is still there. */
  async openLast() {
    if (!prefs.openLastNote || this.current) return
    // the list it was open in first, when that tag is still there
    const scope = prefs.lastScope
    if (scope && (scope.kind !== 'tag' || this.tags.some((tag) => tag.id === scope.id))) {
      this.scope = scope
      await this.refreshNotes()
    }
    const id = prefs.lastNote
    if (!id || this.current) return
    const note = await backend.getNote(id).catch(() => null)
    if (!note || note.trashedAt || this.current || (await focusNoteWindow(id))) return
    this.show(note)
    await this.refreshConflicts()
  }

  async refreshTagsAndNotes() {
    await this.refreshTags()
    await this.refreshNotes()
  }

  async refreshConflicts() {
    this.conflicted = await backend.conflictedNotes()
    const id = this.current?.id
    this.conflict = id && this.conflicted.includes(id) ? await backend.noteConflict(id) : null
  }

  /** Settles the open note's conflict. Whatever is not kept stays in its history. */
  async resolve(keep: Resolution) {
    const note = this.current
    if (!note) return
    await this.flush()
    try {
      await backend.resolveConflict(note.id, keep)
      this.replace(await backend.getNote(note.id))
    } catch (err) {
      this.report(err, 'CONFLICT')
    }
    await this.load()
  }

  async refreshTags() {
    this.tags = await backend.listTags()
    // a tag goes with its last note: viewing it, the list goes back to the
    // notes with no tag
    const scope = this.scope
    if (scope.kind === 'tag' && !this.tags.some((tag) => tag.id === scope.id))
      this.scope = PHONE ? { kind: 'all' } : UNFILED
  }

  async refreshNotes() {
    this.notes = await backend.listNotes(this.scope, prefs.sort)
  }

  /** What the list shows, for the list to know another one from the same
   * one changed. */
  get listPlace(): string {
    return this.hits ? `search ${this.query}` : `${JSON.stringify(this.scope)} ${prefs.sort}`
  }

  async setScope(scope: Scope) {
    await this.flush()
    this.files = false
    this.scope = scope
    if (scope.kind !== 'trash') prefs.lastScope = scope
    this.query = ''
    this.hits = null
    await this.refreshNotes()
  }

  /** The search looks only through the list open, when the setting asks for
   * it and the list is a tag or the notes with no tag. */
  get searchScoped(): boolean {
    return prefs.scopedSearch && (this.scope.kind === 'tag' || this.scope.kind === 'untagged')
  }

  async search(query: string) {
    this.query = query
    const asked = ++this.searches
    const scoped = this.searchScoped
    // the store searches every note: the list's own hits are picked from far
    // more, so a tag's few are not crowded out by the rest
    let found = query.trim()
      ? await backend.search(query, scoped ? SEARCH_LIMIT * 20 : SEARCH_LIMIT + 1)
      : null
    // a search answered after a newer one was asked for is not shown
    if (asked !== this.searches) return
    if (found && scoped) {
      const listed = new Set(this.notes.map((note) => note.id))
      found = found.filter((hit) => listed.has(hit.noteId))
    }
    this.moreHits = (found?.length ?? 0) > SEARCH_LIMIT
    this.hits = found?.slice(0, SEARCH_LIMIT) ?? null
  }

  /** A search result picked: the list moves to where the note lives, its most
   * nested tag, or the notes with no tag. */
  async openFound(id: Id) {
    // back from the note, a phone finds its search again
    if (PHONE) return this.open(id)
    if ((await focusNoteWindow(id)) || !(await this.leave(id))) return
    const note = await backend.getNote(id)
    const deepest = note.tags
      .map((name) => this.tags.find((tag) => tagKey(tag.name) === tagKey(name)))
      .filter((tag) => tag !== undefined)
      .reduce<Tag | undefined>(
        (best, tag) => (!best || tagDepth(tag.name) > tagDepth(best.name) ? tag : best),
        undefined,
      )
    await this.setScope(deepest ? { kind: 'tag', id: deepest.id } : UNFILED)
    this.trail = []
    this.show(note)
    await this.refreshConflicts()
  }

  async open(id: Id | null) {
    this.trail = []
    await this.visit(id)
  }

  private async visit(id: Id | null) {
    // a note is open in one place: the window that has it comes forward
    if (id && (await focusNoteWindow(id))) return
    if (!(await this.leave(id))) return
    this.show(id ? await backend.getNote(id) : null)
    await this.refreshConflicts()
  }

  /** Moves a note to a window of its own: saved and closed here first, so
   * it is never typed in two places. */
  async openInWindow(id: Id) {
    if (this.current?.id === id) {
      if (!(await this.leave())) return
      this.show(null)
      this.inWindow = id
    }
    const note = await backend.getNote(id)
    await openNoteWindow(id, noteName(note))
  }

  private show(note: Note | null) {
    showingNote(note?.id ?? null)
    this.inWindow = null
    prefs.lastNote = note?.id ?? null
    if (this.conflict?.noteId !== note?.id) this.conflict = null
    if (this.current?.id !== note?.id) this.editedAt = 0
    this.current = note
    this.base = note ? { title: note.title, body: note.body } : null
  }

  /** The notes locked: a note window lets go of what it showed, after its
   * queued edit was saved (windows.ts). */
  forget() {
    clearTimeout(this.timer)
    this.pending = {}
    this.editedSince = null
    this.dirty = false
    this.unsaved = false
    this.current = null
    this.base = null
    this.conflict = null
    this.notes = []
    this.tags = []
    this.hits = null
    this.trail = []
  }

  /** Puts a new text of the open note in the editor, an older version
   * brought back for example. */
  replace(note: Note) {
    this.show(note)
    this.revision++
  }

  /**
   * Whether the open note follows other devices' edits as they come in:
   * always between the person's own paired devices, and with a server when
   * it allows co-editing and the person did not turn it off. The sync
   * module sets it.
   */
  coediting: () => boolean = () => false

  /** Another device's text for the open note, the editor patches it in. */
  private adopt(text: { title: string; firstLine: string; body: string }) {
    if (!this.current) return
    this.current.title = text.title
    this.current.firstLine = text.firstLine
    this.current.body = text.body
    this.base = { title: text.title, body: text.body }
  }

  /** Changes from another device were taken in. Lists follow. The open
   * note follows too when co-editing is on (an edit waiting is saved first,
   * the save merges both). With it off the open note stays as shown and
   * edits merge when saved. Changes arriving while this runs are taken in
   * right after, in order, never two at once. */
  async remoteChanged() {
    if (this.following) {
      this.followAgain = true
      return
    }
    this.following = true
    try {
      do {
        this.followAgain = false
        await this.follow()
      } while (this.followAgain)
    } finally {
      this.following = false
    }
  }

  /**
   * The tag being viewed is gone after another device's changes: where its
   * notes went, when the tag or one holding it was renamed or moved there.
   * Read from a note that was in the list, by the tag it has now in place
   * of the one it had.
   */
  private async renamedTag(viewed: string, listed: NoteSummary[], known: Set<string>) {
    for (const was of listed.slice(0, 20)) {
      let note: Note
      try {
        note = await backend.getNote(was.id)
      } catch {
        continue
      }
      for (const old of was.tags.filter((name) => tagWithin(name, viewed))) {
        // what the note's tag holds below the one viewed moved with it
        const below = tagKey(old).slice(tagKey(viewed).length)
        for (const name of note.tags) {
          if (known.has(tagKey(name)) || !tagKey(name).endsWith(below)) continue
          const now = tagKey(name).slice(0, tagKey(name).length - below.length)
          const tag = this.tags.find((t) => tagKey(t.name) === now)
          if (tag) return tag
        }
      }
    }
    return null
  }

  private async follow() {
    const scope = this.scope
    const viewed = scope.kind === 'tag' ? this.tagName(scope.id) : ''
    const listed = this.notes
    const known = new Set(this.tags.map((tag) => tagKey(tag.name)))
    await this.load()
    if (scope.kind === 'tag' && viewed && !this.tags.some((tag) => tag.id === scope.id)) {
      const tag = await this.renamedTag(viewed, listed, known)
      if (tag && this.scope.kind === 'untagged') {
        this.scope = { kind: 'tag', id: tag.id }
        await this.refreshNotes()
      }
    }
    if (this.hits) await this.search(this.query)
    const note = this.current
    if (!note) return
    const follows = this.coediting()
    if (follows) await this.flush()
    const saves = this.saves
    let fresh: Note | null
    try {
      fresh = await backend.getNote(note.id)
    } catch {
      fresh = null
    }
    if (this.current?.id !== note.id) return
    // a save made while the note was read: what was read may be the text
    // from before it, which would take the saved words out of the editor
    if (this.saves !== saves) {
      this.followAgain = true
      return
    }
    if (fresh?.trashedAt) {
      // what was typed so far goes into the note in the trash
      await this.flush()
      if (this.current?.id !== note.id) return
      // saved after the note was read: read again, or the text from
      // before those keys would take them out of the editor
      if (this.saves !== saves) {
        this.current.trashedAt = fresh.trashedAt
        this.followAgain = true
        return
      }
    }
    // gone for good, or in the trash with nobody typing in it: it closes.
    // A note being typed in stays open, in the trash, and says so
    const typing = this.dirty || this.unsaved || Date.now() - this.editedAt < TYPING_MS
    if (!fresh && typing) return this.keepAsNew()
    if (!fresh || (fresh.trashedAt && !this.current.trashedAt && !typing)) {
      clearTimeout(this.timer)
      this.pending = {}
      this.editedSince = null
      this.dirty = false
      this.unsaved = false
      this.show(null)
      if (fresh) toasts.push(noteName(fresh), t('note.trashedElsewhere'))
      return
    }
    this.current.trashedAt = fresh.trashedAt
    this.current.pinned = fresh.pinned
    this.current.tags = fresh.tags
    this.current.folderId = fresh.folderId
    if (!follows) return
    // keys typed while the note was read stay: the editor shows them, and
    // their save, made from the text they started from, brings the merge
    this.serializeEditor?.()
    if (this.dirty || this.saving) return
    if (fresh.title !== this.current.title || fresh.body !== this.current.body) this.adopt(fresh)
  }

  /**
   * Saves the open note before another takes its place. A note left with no
   * title and no text is not kept: creating one and backing out leaves
   * nothing behind. False, staying on the note, when its edit could not be
   * saved: the queued edit belongs to it.
   */
  private async leave(next: Id | null = null) {
    await this.flush()
    if (this.unsaved) return false
    const note = this.current
    if (note && note.id !== next && !note.title.trim() && prefs.nameFromAttachment) {
      try {
        if (await this.nameAfterAttachment(note.id)) return true
      } catch (err) {
        this.report(err, 'NOTE')
      }
    }
    if (!note || note.id === next || note.title.trim() || note.body.trim() || note.pinned)
      return true
    try {
      if (await backend.discardIfBlank(note.id)) await this.refreshNotes()
    } catch (err) {
      this.report(err, 'NOTE')
    }
    return true
  }

  /** Gives an untitled note its first attachment's name, without the
   * extension. True when it did. */
  private async nameAfterAttachment(id: Id) {
    const [first] = (await backend.listAttachments(id)).sort((a, b) => a.createdAt - b.createdAt)
    const title = first?.fileName.replace(/\.[^.]+$/, '').trim()
    if (!title) return false
    await backend.updateNote(id, { title, baseTitle: '' })
    await this.refreshNotes()
    return true
  }

  async openByTitle(title: string, heading: string | null = null) {
    const id = await backend.resolveLink(title)
    if (id) {
      this.pendingHeading = heading
      await this.openLinked(id)
    }
    return id !== null
  }

  /** Opens a note reached from the open one, a link or a backlink: back
   * comes to the open one again. */
  async openLinked(id: Id) {
    const from = this.current?.id
    await this.visit(id)
    if (from && from !== id && this.current?.id === id) this.trail = [...this.trail, from]
  }

  /** Goes back to the note a link was followed from. */
  async back() {
    const id = this.trail.at(-1)
    if (!id) return
    this.trail = this.trail.slice(0, -1)
    // it may have gone to the trash since
    await this.visit(id).catch((err: unknown) => this.report(err, 'OPEN'))
  }

  /**
   * Creates a note in the current folder. With open false it is only
   * stored, for callers that finish it (attachments) before showing it: the
   * editor reads the body once, when the note opens.
   */
  async create(initial?: { title?: string; body?: string }, open?: true): Promise<Note | null>
  async create(initial: { title?: string; body?: string }, open: false): Promise<Note>
  async create(initial: { title?: string; body?: string } = {}, open = true) {
    const tags = this.scope.kind === 'tag' ? [this.tagName(this.scope.id)] : []
    if (!open) {
      const note = await backend.createNote({ ...initial, tags })
      await this.refreshNotes()
      return note
    }
    this.making = true
    try {
      if (!(await this.leave())) return null
      const note = await backend.createNote({ ...initial, tags })
      this.trail = []
      this.fresh = note.id
      this.show(note)
      await this.refreshNotes()
      return note
    } catch (err) {
      // what the store refused is said here, a bug goes to the error notice
      if (errorKind(err) === 'unknown') throw err
      this.report(err, 'CREATE')
      return null
    } finally {
      this.making = false
    }
  }

  /** A copy of a note, in the same folder and with its files, opened in its place. */
  async duplicate(id: Id) {
    if (!(await this.leave())) return
    try {
      const source = await backend.getNote(id)
      const copy = await backend.createNote({
        title: t('note.copyTitle', { title: noteName(source) }),
        body: source.body,
        tags: source.tags,
      })
      // the same names, so the text's links and images find them
      for (const file of await backend.attachmentFiles(id)) {
        if (!file.here) await backend.fetchAttachment(file.sha256)
        const bytes = await backend.readAttachment(file.sha256)
        await backend.addAttachment(
          copy.id,
          new File([bytes], file.fileName, { type: file.mimeType }),
        )
      }
      this.show(copy)
    } catch (err) {
      this.report(err, 'COPY')
    }
    await this.refreshNotes()
  }

  /** Saves a note as a Markdown file where the person chooses, as the
   * export writes it. */
  async exportNote(id: Id) {
    await this.flush()
    try {
      const file = await backend.noteMarkdown(id)
      const path = await pickToSave({
        defaultPath: file.name,
        filters: [{ name: 'Markdown', extensions: ['md'] }],
      })
      if (!path) return
      if (WEB) download(file.text, path, 'text/markdown')
      else await writeTextFile(path, file.text)
    } catch (err) {
      this.report(err, 'EXPORT')
    }
  }

  /**
   * Creates a note from each markdown file, in the current folder or else the
   * first one its front matter names, and opens the last one. Other files are skipped and reported.
   */
  async importFiles(files: File[]) {
    const markdown = files.filter(isMarkdownFile)
    // nothing failed, a passing message is enough
    if (markdown.length < files.length)
      toasts.push(t('list.import'), namedError('notMarkdown', 'IMPORT'))
    // nothing to import: the open note stays open, so it must stay too
    if (markdown.length === 0 || !(await this.leave())) return
    const here = this.scope.kind === 'tag' ? this.tagName(this.scope.id) : null
    try {
      let last: Note | null = null
      for (const file of markdown) {
        const { title, body, tags, pinned } = parseMarkdownFile(file.name, await file.text())
        const placed = placeTags(here, tags, body)
        last = await backend.createNote({
          title,
          body: placed.body,
          tags: placed.folder === null ? [] : [placed.folder],
          pinned,
        })
      }
      this.show(last)
    } catch (err) {
      this.report(err, 'IMPORT')
    }
    await this.refreshTagsAndNotes()
  }

  /** Queues an edit of the open note and saves after a short pause. */
  edit(change: NoteChange) {
    if (!this.current) return
    Object.assign(this.current, change)
    Object.assign(this.pending, change)
    this.dirty = true
    clearTimeout(this.timer)
    const now = Date.now()
    this.editedAt = now
    this.editedSince ??= now
    const left = this.editedSince + SAVE_AT_MOST_MS - now
    this.timer = setTimeout(() => void this.flush(), Math.max(0, Math.min(SAVE_DELAY_MS, left)))
  }

  /** The open editor's own save: it turns typing into markdown after a
   * short pause, so a flush asks it first (lock, close). */
  serializeEditor: (() => void) | null = null

  /** Saves a queued edit now. Called before leaving a note and on close.
   * A save still on its way ends first: the next one starts from what it
   * stored, so the same typing is never merged twice. */
  async flush() {
    this.serializeEditor?.()
    clearTimeout(this.timer)
    while (this.saving) await this.saving
    if (!this.current || Object.keys(this.pending).length === 0) return
    const save = this.save()
    this.saving = save
    try {
      await save
    } finally {
      this.saving = null
    }
  }

  private async save() {
    const note = this.current
    const change = this.pending
    if (!note) return
    this.pending = {}
    this.editedSince = null
    const base = this.base
    const sent: NoteChange = { ...change }
    if (base && change.title !== undefined) sent.baseTitle = base.title
    if (base && change.body !== undefined) sent.baseBody = base.body
    this.saves++
    try {
      const saved = await this.store(note.id, sent).finally(() => this.saves++)
      // what an earlier try said (a full disk) is over once one goes through
      if (this.error?.code.startsWith('SAVE-')) this.error = null
      if (this.current?.id === saved.id) {
        // keys typed during the save are queued now, not after the editor's
        // own pause: text put in the editor below never replaces them
        this.serializeEditor?.()
        const merged =
          (change.title !== undefined && saved.title !== change.title) ||
          (change.body !== undefined && saved.body !== change.body)
        const queued = Object.keys(this.pending).length > 0
        this.unsaved = false
        this.current.firstLine = saved.firstLine
        if (!queued) {
          this.current.updatedAt = saved.updatedAt
          this.dirty = false
        }
        // another device's edit came in while this one was typed: with
        // co-editing the editor takes in the merge of both
        if (merged && !queued && this.coediting()) this.adopt(saved)
        // otherwise the editor goes on from the text it sent, which the
        // store holds merged now: the next save is that text's change,
        // never the same typing merged a second time. What was not sent
        // keeps the text it started from, whatever the store holds
        else if (base)
          this.base = {
            title: change.title ?? base.title,
            body: change.body ?? base.body,
          }
      }
      await Promise.all([this.refreshNotes(), this.refreshConflicts()])
      if (change.title !== undefined) await this.refreshTags()
    } catch (err) {
      if (this.current?.id !== note.id) return this.report(err, 'SAVE')
      if (errorKind(err) === 'notFound') return this.keepAsNew()
      // the edit is queued again, ahead of any typed since, and tried again
      this.pending = { ...change, ...this.pending }
      this.unsaved = true
      clearTimeout(this.timer)
      this.timer = setTimeout(() => void this.flush(), RETRY_DELAY_MS)
      this.report(err, 'SAVE')
    }
  }

  /**
   * The open note was deleted for good while it was being typed in, by a
   * cleanup or on another device: what the editor holds becomes a new note
   * instead of going with it.
   */
  private async keepAsNew() {
    const note = this.current
    if (!note) return
    this.serializeEditor?.()
    clearTimeout(this.timer)
    this.pending = {}
    this.editedSince = null
    this.dirty = false
    this.unsaved = false
    if (!note.title.trim() && !note.body.trim()) {
      this.show(null)
      await this.refreshNotes()
      return
    }
    const copy = { title: note.title, body: note.body, tags: [...note.tags], pinned: note.pinned }
    let kept: Note
    try {
      kept = await backend.createNote({ ...copy, folderId: note.folderId })
    } catch (err) {
      // its folder went too
      if (errorKind(err) !== 'notFound') throw err
      kept = await backend.createNote(copy)
    }
    this.show(kept)
    toasts.push(noteName(kept), t('note.keptAsNew'))
    await this.refreshTagsAndNotes()
  }

  /** Stores an edit of the open note, in the trash too when another device
   * moved the note there while it was typed. */
  private async store(id: Id, sent: NoteChange) {
    try {
      return await backend.updateNote(id, sent)
    } catch (err) {
      if (errorKind(err) !== 'invalid') throw err
      if (!(await backend.getNote(id)).trashedAt) throw err
      return backend.updateNote(id, { ...sent, inTrash: true })
    }
  }

  /** Puts a note in a folder, made if needed, out of any it was in. Null for
   * no folder. */
  async moveNote(id: Id, folder: string | null) {
    await backend.setNoteTags(id, folder === null ? [] : [folder])
    if (this.current?.id === id) this.current.tags = (await backend.getNote(id)).tags
    await this.refreshTagsAndNotes()
  }

  async togglePin(id: Id, pinned: boolean) {
    await backend.setPinned(id, pinned)
    if (this.current?.id === id) this.current.pinned = pinned
    await this.refreshNotes()
  }

  async trash(id: Id) {
    const open = this.current?.id === id
    const listed = this.notes.find((n) => n.id === id)
    const title = (open ? this.current : listed)?.title ?? ''
    if (open) {
      await this.flush()
      this.current = null
    }
    await backend.trashNote(id)
    await this.refreshTagsAndNotes()
    this.trashed++
    toasts.push(noteName({ title, firstLine: listed?.firstLine }), t('note.trashed'), {
      label: t('note.undoTrash'),
      run: () => void this.restore(id).then(() => (open ? this.open(id) : undefined)),
    })
  }

  async restore(id: Id) {
    await backend.restoreNote(id)
    await this.refreshTagsAndNotes()
  }

  async purge(id: Id) {
    if (this.current?.id === id) this.current = null
    await backend.purgeNote(id)
    await this.refreshNotes()
  }

  /** Makes a tag that stays without notes, returning its id. */
  async createTag(name: string) {
    const id = await backend.createTag(name)
    await this.refreshTags()
    return id
  }

  /** Renames a tag or moves it with a path; the notes follow. */
  async renameTag(id: Id, name: string) {
    await backend.renameTag(id, name)
    await this.reloadTagged()
  }

  async setTagColor(id: Id, color: TagColor | null) {
    await backend.setTagColor(id, color)
    await this.refreshTags()
  }

  /** Takes a tag and the tags it holds off every note. */
  async deleteTag(id: Id) {
    await backend.deleteTag(id)
    await this.reloadTagged()
  }

  /** After a tag changed on many notes: the list, the open note's tags. */
  private async reloadTagged() {
    if (this.current) this.current.tags = (await backend.getNote(this.current.id)).tags
    await this.refreshTagsAndNotes()
  }

  tagName(id: Id): string {
    return this.tags.find((t) => t.id === id)?.name ?? ''
  }

  /** Shows a failure in `area`, see lib/errors. */
  report(err: unknown, area: string) {
    this.error = shownError(err, area)
    console.error(err)
  }
}

export const workspace = new Workspace()
