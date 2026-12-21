<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Live rendered markdown editor (TipTap). Markdown goes in, markdown comes
     out through onchange, serialized after a short pause so typing in long
     notes stays light. -->
<script lang="ts">
  import { Image as TauriImage } from '@tauri-apps/api/image'
  import { writeImage } from '@tauri-apps/plugin-clipboard-manager'
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import { toasts } from '../lib/toast.svelte'
  import { headingSlug } from './headingSlug'
  import { Editor } from '@tiptap/core'
  import type { Node as PMNode } from '@tiptap/pm/model'
  import { NodeSelection, TextSelection, type Selection } from '@tiptap/pm/state'
  import { onDestroy, onMount } from 'svelte'
  import { pickToSave } from '../lib/pick'
  import { ATTACHMENT_PREFIX, openAttachment } from '../lib/attachments'
  import { backend, type AttachmentFile } from '../lib/backend'
  import { errorCode, namedError, shownError, type ShownError } from '../lib/errors'
  import { shrinkImage, thumbnailOf } from '../lib/images'
  import { FILES_CHANGED } from '../lib/sync.svelte'
  import { t } from '../lib/i18n.svelte'
  import Icon from '../lib/icons/Icon.svelte'
  import { overlay, SEPARATOR, textItems, type Around, type MenuItem } from '../lib/overlay.svelte'
  import type { IconName } from '../lib/icons/sets'
  import { LEADING, prefs, shortcutFor } from '../lib/prefs.svelte'
  import type { ActionId } from '../lib/shortcuts'
  import { workspace } from '../lib/workspace.svelte'
  import { isMarkdownFile } from '../lib/importing'
  import { droppedNote } from '../lib/noteDrag'
  import { createExtensions } from './extensions'
  import { aroundEdit, asWritten } from './asWritten'
  import { deleteLine } from './deleteLine'
  import { savedMarkdown } from './savedMarkdown'
  import { linkAddress } from './linkAddress'
  import { patchMarkdown, REMOTE } from './patch'
  import { keepBlankLines, looksLikeMarkdown } from './pasteMarkdown'
  import { copiedText, evenSerializer, pastedText, withBlankLines } from './clipboardText'
  import { ATTACHMENTS_CHANGED, setImageLayout, WRAPS, type Wrap } from './extensions/image'
  import { findKey, setFindCurrent, setFindQuery, type FindState } from './extensions/find'
  import { SmoothTyping } from './extensions/smoothCaret'
  import type { SuggestEvent } from './extensions/wikiLink'
  import TableTools from './TableTools.svelte'
  import Toolbar from './Toolbar.svelte'
  import WikiSuggest from './WikiSuggest.svelte'
  import { HANDHELD, MOBILE, TOUCH } from '../lib/platform'
  import { pageZoom } from '../lib/uiSize'
  import './editor.css'

  let {
    noteId,
    markdown,
    onchange,
    onpending,
    onopenlink,
    loose = false,
    toolbar = true,
    start = false,
    onstart,
    find = '',
    onfound,
  }: {
    noteId: string
    markdown: string
    onchange: (markdown: string) => void
    /** Typing waits to be passed on (true), or turned out to change nothing
     * (false): the header says Saving from the first key. */
    onpending?: (pending: boolean) => void
    onopenlink: (title: string, heading: string | null) => Promise<boolean>
    /** A file opened with the app, outside the notes: nothing here reads or
     * writes the notes (no attachments, no links to notes). */
    loose?: boolean
    /** Off when the page shows the formatting buttons itself. */
    toolbar?: boolean
    /** The caret goes in the text once it is there, a new note's. */
    start?: boolean
    onstart?: () => void
    /** Words to find in the note, every match marked; empty finds nothing. */
    find?: string
    /** The number of matches and the one shown (from 0, -1 for none),
     * whenever either changes: new words, another match, an edit. */
    onfound?: (count: number, current: number) => void
  } = $props()

  /** Idle time before the document is turned back into markdown. */
  const SERIALIZE_DELAY_MS = 250
  /** Typing with no such pause is turned into markdown this often all the
   * same, so it is saved and reaches the other devices while it goes on. */
  const SERIALIZE_AT_MOST_MS = 2000
  /** What the formatting buttons work on when the page shows them itself. */
  export const formatting = () => ({ editor: editor ?? undefined, tick })
  export const addLink = () => void promptLink()
  export const pickImages = () => fileInput.click()

  /** Touch screens have the toolbar fixed over the bottom of the note: the
   * caret is kept above it, not just inside the window. */
  const CLEAR_BELOW = TOUCH ? 96 : 5

  /** The keyboard opening shrinks the window: the caret goes back above it. */
  function keepCaret() {
    if (editor?.isFocused) editor.commands.scrollIntoView()
  }

  let element: HTMLDivElement
  let editor: Editor | null = $state(null)
  /** Bumped on every transaction so toolbar states recompute. */
  let tick = $state(0)
  // the editor's own teardown blurs it, a transaction Svelte may not count
  let destroyed = false
  let timer: ReturnType<typeof setTimeout> | undefined
  // a lookup table read by the image view, never rendered, so it need not be reactive
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  const urls = new Map<string, string>()
  let suggest: SuggestEvent | null = $state(null)
  let suggestRef: WikiSuggest | undefined = $state()
  let fileInput: HTMLInputElement
  /**
   * Document as opened. Markdown written by other apps (or older versions of
   * this one) can serialize differently without any edit, comparing the
   * documents keeps that from saving and bumping the note's date.
   */
  let opened: PMNode | null = null

  /**
   * A name from a link, as written. A broken escape (`%E0%A4%A`) would
   * throw and leave the note unopened for everyone who reads it: it stays
   * as it is instead.
   */
  function decoded(text: string, decode = decodeURIComponent): string {
    try {
      return decode(text)
    } catch {
      return text
    }
  }

  /** attachments/<name> in markdown, a real url in the webview. */
  function resolveSrc(src: string): string {
    if (!src.startsWith(ATTACHMENT_PREFIX)) return src
    return urls.get(decoded(src.slice(ATTACHMENT_PREFIX.length))) ?? ''
  }

  /** The note's attachments by name, with where each file stands. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  const files = new Map<string, AttachmentFile>()
  /** Bumped when files arrive, so an image that failed loads again. */
  let version = 0

  /**
   * An image shows its file when it is here, else its preview while the
   * file is fetched. Other files are fetched when opened.
   */
  function remember(file: AttachmentFile) {
    files.set(file.fileName, file)
    const sha = file.here || !file.thumbSha256 ? file.sha256 : file.thumbSha256
    const url = backend.fileUrl(sha)
    // a blob url (the browser's test backend) takes no query
    urls.set(file.fileName, url.startsWith('blob:') ? url : `${url}?v=${version}`)
    if (!file.here && file.mimeType.startsWith('image/') && !file.refused)
      void backend.fetchAttachment(file.sha256).catch(() => {})
  }

  async function lookAgain() {
    if (loose) return
    version += 1
    for (const file of await backend.attachmentFiles(noteId)) remember(file)
    window.dispatchEvent(new Event(ATTACHMENTS_CHANGED))
  }

  /** What can be done with a file of the note: open it, save a copy, remove it. */
  function fileItems(file: AttachmentFile): MenuItem[] {
    return [
      { label: t('files.open'), icon: 'openFile', run: () => void openFile(file) },
      { label: t('files.saveCopy'), icon: 'export', run: () => void saveCopy(file) },
      { label: t('files.remove'), icon: 'trash', run: () => void removeFile(file) },
    ]
  }

  /** The picture itself goes on the clipboard; Android's takes text only. */
  /** An address that cannot be a link, said as an error. */
  const linkRefused = (): ShownError => ({
    kind: 'refused',
    reason: t('editor.linkRefused'),
    code: errorCode('LINK', 'refused'),
  })

  const picturesCopy = (file: AttachmentFile) =>
    file.mimeType.startsWith('image/') && backend.native && !HANDHELD

  /** Puts a picture of the note on the clipboard, as an image other apps
   * paste. Says whether it went. */
  async function copyImage(file: AttachmentFile): Promise<boolean> {
    try {
      if (!file.here) await backend.fetchAttachment(file.sha256)
      const bytes = await backend.readAttachment(file.sha256)
      const bitmap = await createImageBitmap(new Blob([bytes], { type: file.mimeType }))
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
      const context = canvas.getContext('2d')
      if (!context) throw new Error('no canvas')
      context.drawImage(bitmap, 0, 0)
      const pixels = context.getImageData(0, 0, bitmap.width, bitmap.height).data
      const image = await TauriImage.new(new Uint8Array(pixels.buffer), bitmap.width, bitmap.height)
      await writeImage(image)
      return true
    } catch (err) {
      console.warn('copy image failed', err)
      toasts.push(t('files.title'), {
        ...shownError(err, 'COPY'),
        reason: t('files.imageNotCopied'),
      })
      return false
    }
  }

  /** Copies the image a selection holds, when it is one of the note's
   * pictures the clipboard takes; false leaves the copy to the editor. */
  function copySelectedImage(selection: Selection, event: ClipboardEvent, cut: boolean): boolean {
    if (!(selection instanceof NodeSelection) || selection.node.type.name !== 'image') return false
    const src = String(selection.node.attrs.src ?? '')
    if (!src.startsWith(ATTACHMENT_PREFIX)) return false
    const file = files.get(decoded(src.slice(ATTACHMENT_PREFIX.length)))
    if (!file || !picturesCopy(file)) return false
    event.preventDefault()
    void copyImage(file).then((done) => {
      if (done && cut) editor?.chain().focus().deleteSelection().run()
    })
    return true
  }

  /** The menu of a file linked in the text. */
  function fileMenu(event: MouseEvent, file: AttachmentFile) {
    const copy: MenuItem[] = picturesCopy(file)
      ? [
          {
            label: t('files.copyImage'),
            icon: 'copy',
            run: () =>
              void copyImage(file).then(
                (done) => done && toasts.push(t('files.title'), t('files.imageCopied')),
              ),
          },
        ]
      : []
    overlay.openMenu(event, [...copy, ...fileItems(file)])
  }

  /** Cut and copy for the image under the menu, selected like text would
   * be: the picture itself on the clipboard where it can go, the editor's
   * own copy elsewhere. Then the rest of the text menu. */
  function imageItems(current: Editor, file: AttachmentFile, field: HTMLElement): MenuItem[] {
    const copy = () =>
      picturesCopy(file) ? copyImage(file) : Promise.resolve(document.execCommand('copy'))
    const [, , ...rest] = textItems(field)
    return [
      {
        label: t('menu.cut'),
        run: () =>
          void copy().then((done) => done && current.chain().focus().deleteSelection().run()),
      },
      { label: t('menu.copy'), run: () => void copy() },
      ...rest,
    ]
  }

  /** The file an image of the text shows, if it is one of the note's. */
  function fileOfImage(img: HTMLImageElement): AttachmentFile | undefined {
    const src = img.getAttribute('src') ?? ''
    for (const [name, url] of urls) if (url === src) return files.get(name)
    return undefined
  }

  /**
   * Removes a file from the note: its images and links go from the text,
   * the file is marked removed (kept a while, so other devices and an undo
   * of the text still find it, then deleted).
   */
  export async function removeFile(file: AttachmentFile) {
    const current = editor
    if (!current) return
    const target = ATTACHMENT_PREFIX + encodeURI(file.fileName)
    const points = (src: unknown) =>
      typeof src === 'string' &&
      (src === target || decoded(src, decodeURI) === decoded(target, decodeURI))
    const ranges: [number, number][] = []
    current.state.doc.descendants((node, pos) => {
      if (node.type.name === 'image' && points(node.attrs.src))
        ranges.push([pos, pos + node.nodeSize])
      else if (
        node.isText &&
        node.marks.some((m) => m.type.name === 'link' && points(m.attrs.href))
      )
        ranges.push([pos, pos + node.nodeSize])
    })
    if (ranges.length > 0) {
      const tr = current.state.tr
      for (const [from, to] of ranges.reverse()) tr.delete(from, to)
      current.view.dispatch(tr)
    }
    try {
      await backend.removeAttachment(file.id)
      files.delete(file.fileName)
      save()
    } catch (err) {
      workspace.report(err, 'FILES')
    }
  }

  async function openFile(file: AttachmentFile) {
    try {
      await openAttachment(file)
    } catch (err) {
      workspace.report(err, 'FILES')
    }
  }

  async function saveCopy(file: AttachmentFile) {
    try {
      if (!file.here) await backend.fetchAttachment(file.sha256)
      const path = await pickToSave({ defaultPath: file.fileName })
      if (path) await backend.saveAttachment(file.sha256, path)
    } catch (err) {
      workspace.report(err, 'FILES')
    }
  }

  /** Editor bindings for formatting actions, from the user's shortcut settings. */
  function keyBindings(): Record<string, () => boolean> {
    const run = (action: ActionId) => {
      const chain = () => editor?.chain().focus()
      const commands: Partial<Record<ActionId, () => boolean>> = {
        bold: () => chain()?.toggleBold().run() ?? false,
        italic: () => chain()?.toggleItalic().run() ?? false,
        strike: () => chain()?.toggleStrike().run() ?? false,
        code: () => chain()?.toggleCode().run() ?? false,
        checklist: () => chain()?.toggleTaskList().run() ?? false,
        link: () => (void promptLink(), true),
        deleteLine: () => (editor ? deleteLine(editor) : false),
      }
      return commands[action]?.() ?? false
    }
    const tiptapKey = (binding: string) =>
      binding
        .split('+')
        .map((part) => (part.length === 1 ? part.toLowerCase() : part))
        .join('-')
    const actions: ActionId[] = [
      'bold',
      'italic',
      'strike',
      'code',
      'checklist',
      'link',
      'deleteLine',
    ]
    return Object.fromEntries(actions.map((a) => [tiptapKey(shortcutFor(a)), () => run(a)]))
  }

  /** When the typing not passed on yet began. */
  let typingSince: number | null = null

  function scheduleSave() {
    clearTimeout(timer)
    onpending?.(true)
    const now = performance.now()
    typingSince ??= now
    const left = typingSince + SERIALIZE_AT_MOST_MS - now
    timer = setTimeout(save, Math.max(0, Math.min(SERIALIZE_DELAY_MS, left)))
  }

  /** The markdown the editor shows: what it opened with, sent, or took in. */
  let shown = ''

  /** The editor's own Markdown for `opened`, read when first needed. */
  let openedText: string | null = null

  /**
   * What is saved for the editor's Markdown `now`: the lines the person left
   * alone stay as the note has them, when it is written in another form than
   * the editor's (imported, typed as raw text). Kept only when it reads as
   * the same note.
   */
  function written(current: Editor, now: string) {
    const manager = current.markdown
    if (!opened || !manager) return now
    openedText ??= savedMarkdown(manager, opened.toJSON()).markdown
    if (openedText === markdown) return now
    const reads = (text: string) =>
      savedMarkdown(manager, manager.parse(text)).markdown.trimEnd() === now.trimEnd()
    const kept = asWritten(markdown, openedText, now)
    if (kept === now || reads(kept)) return kept
    // the lines around the change, at least, stay as written
    const around = aroundEdit(markdown, openedText, now)
    return reads(around) ? around : now
  }

  function save() {
    clearTimeout(timer)
    typingSince = null
    if (!editor) return
    if (opened && editor.state.doc.eq(opened)) return void onpending?.(false)
    if (!editor.markdown) return
    const { markdown: now, error } = savedMarkdown(editor.markdown, editor.getJSON())
    if (error) {
      workspace.error = namedError('markdown', 'SAVE')
      console.error(error)
    }
    const next = written(editor, now)
    shown = next
    if (next !== markdown) onchange(next)
    else onpending?.(false)
    // what is saved is the new start: an edit taken back afterwards (a file
    // inserted then removed) differs from it, and is saved too
    opened = editor.state.doc
    openedText = now
  }

  // another device's text for this note: patched in, the caret stays
  $effect(() => {
    const incoming = markdown
    if (!editor || incoming === shown) return
    shown = incoming
    if (patchMarkdown(editor, incoming)) {
      opened = editor.state.doc
      openedText = null
    }
  })

  /** What a file's mention is in the text: the image itself, or a link to it. */
  function mentionOf(file: { fileName: string; mimeType: string }) {
    const src = ATTACHMENT_PREFIX + encodeURI(file.fileName)
    return file.mimeType.startsWith('image/')
      ? { type: 'image', attrs: { src, alt: file.fileName.replace(/\.[^.]+$/, '') } }
      : { type: 'text', text: file.fileName, marks: [{ type: 'link', attrs: { href: src } }] }
  }

  /** Whether the person placed the caret in this note since it opened. */
  let placed = false

  /** The find as onfound last told it. */
  let reported: FindState | undefined

  $effect(() => {
    const words = find
    if (editor && words !== findKey.getState(editor.state)?.query)
      editor.view.dispatch(setFindQuery(editor.state.tr, words))
  })

  /** Shows the next match (1) or the one before (-1), going round. */
  export function findStep(by: 1 | -1) {
    const state = editor && findKey.getState(editor.state)
    if (!editor || !state || state.found.length === 0) return
    const count = state.found.length
    editor.view.dispatch(setFindCurrent(editor.state.tr, (state.current + by + count) % count))
  }

  /** Stops finding, the match shown selected and the typing back in the note. */
  export function findEnd() {
    if (!editor) return
    const shown = findKey.getState(editor.state)
    const match = shown?.found[shown.current]
    const tr = setFindQuery(editor.state.tr, '')
    if (match) tr.setSelection(TextSelection.create(tr.doc, match.from, match.to))
    editor.view.dispatch(tr)
    editor.view.focus()
  }

  /** Passes on typing still waiting for its pause. */
  export function flush() {
    save()
  }

  /** Puts the caret at the start of the text: Enter in the title. */
  export function focusStart() {
    if (!editor) return
    // TipTap's focus waits for a frame: the caret moves at once
    editor.view.focus()
    editor.commands.focus('start')
  }

  /** Puts the caret on a line of its own after the block ending at `after`:
   * the empty line already there, or a new one. */
  function writeAfter(after: number) {
    if (!editor) return
    const { state } = editor
    const next = state.doc.nodeAt(after)
    const tr = state.tr
    if (!(next?.type.name === 'paragraph' && next.content.size === 0))
      tr.insert(after, state.schema.node('paragraph'))
    tr.setSelection(TextSelection.create(tr.doc, after + 1)).scrollIntoView()
    editor.view.dispatch(tr)
    editor.view.focus()
  }

  /** Only images on this line, nothing to write beside. */
  const imagesOnly = (block: PMNode) => {
    let only = block.type.name === 'paragraph' && block.childCount > 0
    block.forEach((child) => (only &&= child.type.name === 'image'))
    return only
  }

  /** A tap under the note's last line: the caret at its end, or on a line of
   * its own when the note ends with something that takes no text after it
   * (images alone, a table, code). */
  export function writeAtEnd() {
    if (!editor) return
    const last = editor.state.doc.lastChild
    if (last?.type.name === 'paragraph' && !imagesOnly(last)) {
      editor.view.focus()
      editor.commands.focus('end')
    } else writeAfter(editor.state.doc.content.size)
  }

  /** Mentions a file of the note on a line of its own, under the caret's
   * line, or at the end when the caret was never placed (it would sit
   * before the first word otherwise). An empty line takes it as it is, so
   * files mentioned one after another go one per line. */
  export function mentionFile(file: AttachmentFile) {
    if (!editor) return
    editor.commands.focus(placed ? null : 'end')
    const caret = editor.state.selection.$from
    if (caret.parent.isTextblock && caret.parent.content.size === 0)
      editor.commands.insertContent(mentionOf(file))
    else
      editor.commands.insertContentAt(caret.depth > 0 ? caret.after() : caret.pos, {
        type: 'paragraph',
        content: [mentionOf(file)],
      })
  }

  /** Adds files to the note without mentioning them in the text. */
  export async function attachFiles(chosen: File[]) {
    await insertFiles(chosen, undefined, false)
    window.dispatchEvent(new Event(ATTACHMENTS_CHANGED))
  }

  /** The files a paste carries, as files or as file items (WebKitGTK's way). */
  function filesOf(data: DataTransfer | null): File[] {
    const files = [...(data?.files ?? [])]
    if (files.length > 0 || !data) return files
    return [...data.items].flatMap((item) => {
      const file = item.kind === 'file' ? item.getAsFile() : null
      return file ? [file] : []
    })
  }

  /** A paste that is an image the page cannot read itself. */
  function copiedImage(data: DataTransfer, text: string): boolean {
    if (data.types.some((type) => type.startsWith('image/'))) return true
    if (data.types.includes('text/uri-list')) return true
    // WebKitGTK gives the page nothing for a picture another app put on the
    // clipboard, then pastes it itself as a blob address that dies with the
    // page: the picture is read from the system instead
    if (data.types.length === 0) return true
    const lines = text.trim().split('\n')
    return lines.every((line) =>
      /^(file:\/\/|\/)\S.*\.(png|jpe?g|gif|webp|avif|bmp)$/i.test(line.trim()),
    )
  }

  /**
   * Files dropped from a file manager. On Linux the window takes them itself
   * (WebKitGTK gives the page only their paths): the app keeps the dropped
   * files and the page asks for them by number. Markdown files become notes,
   * as a drop on the page makes them. Elsewhere this never fires and the
   * page's own drop (handleDrop, dropFiles) gets the files.
   */
  async function dropFromSystem(x: number, y: number) {
    if (!editor) return
    let found: { name: string; mime: string }[] = []
    try {
      found = await backend.droppedFiles()
    } catch (err) {
      workspace.report(err, 'ATTACH')
    }
    const files: File[] = []
    for (const [index, dropped] of found.entries()) {
      try {
        const bytes = await backend.droppedFile(index)
        files.push(new File([bytes], dropped.name, { type: dropped.mime }))
      } catch (err) {
        workspace.report(err, 'ATTACH')
      }
    }
    // attached before the import, which opens the new notes in this one's place
    const attached = files.filter((file) => !isMarkdownFile(file))
    if (attached.length > 0) {
      // where the pointer let go, in the note; the end of the cursor otherwise
      const at = editor.view.posAtCoords({ left: x, top: y })?.pos
      await insertFiles(attached, at)
    }
    const notes = files.filter(isMarkdownFile)
    if (notes.length > 0) await workspace.importFiles(notes)
  }

  /** Files the page got dropped beside or under the text, where the editor
   * takes no drop: they go at the end. */
  export async function dropFiles(chosen: File[]) {
    if (loose) return
    writeAtEnd()
    await insertFiles(chosen)
  }

  /** The clipboard's images read by the app; its text when it holds none. */
  async function pasteFromSystem(text: string) {
    const found = loose ? [] : await backend.clipboardImages().catch(() => [])
    if (found.length === 0) {
      if (text) editor?.view.pasteText(text)
      return
    }
    const files: File[] = []
    for (const [index, image] of found.entries()) {
      const bytes = await backend.clipboardImage(index).catch(() => null)
      if (bytes) files.push(new File([bytes], image.name, { type: image.mime }))
    }
    await insertFiles(files)
  }

  async function insertFiles(chosen: File[], at?: number, mention = true) {
    if (loose) return
    const policy = (await backend.filesInfo().catch(() => null))?.policy
    for (const picked of chosen) {
      try {
        const file = policy?.imageMaxPx
          ? await shrinkImage(picked, policy.imageMaxPx, policy.imageQuality / 100)
          : picked
        const attachment = await backend.addAttachment(noteId, file)
        // a preview for phones and slow links, only worth it with a server
        const thumb = policy?.thumbnails ? await thumbnailOf(file) : null
        if (thumb) await backend.setAttachmentThumb(attachment.id, thumb)
        remember({
          ...attachment,
          thumbSha256: attachment.thumbSha256,
          here: true,
          refused: null,
        })
        if (!mention) continue
        const content = mentionOf({ fileName: attachment.fileName, mimeType: file.type })
        const chain = editor?.chain().focus()
        if (at !== undefined) chain?.insertContentAt(at, content).run()
        else chain?.insertContent(content).run()
      } catch (err) {
        workspace.report(err, 'ATTACH')
      }
    }
  }

  /** Notes for [[query, or headings of a note for [[Note#query. */
  /** A note dragged from the list in as a link where it was dropped. Links
   * go by title: a note with none has nothing to link by. */
  async function linkNote(id: string, at: number) {
    const title = (await backend.getNote(id)).title.trim()
    if (!title || !editor) return
    // set apart from a word it lands against
    const before = at > 0 ? editor.state.doc.textBetween(at - 1, at, '\n', '\n') : ''
    const apart = before && !/\s/.test(before) ? [{ type: 'text', text: ' ' }] : []
    editor
      .chain()
      .focus()
      .insertContentAt(at, [
        ...apart,
        { type: 'wikiLink', attrs: { target: title, heading: null } },
        { type: 'text', text: ' ' },
      ])
      .run()
  }

  async function suggestLinks(query: string) {
    if (loose) return []
    const hash = query.indexOf('#')
    if (hash < 0) {
      const notes = await backend.linkSuggestions(query, 8)
      return notes.filter((n) => n.id !== noteId).map((n) => ({ title: n.title }))
    }
    const title = query.slice(0, hash).trim()
    const prefix = query
      .slice(hash + 1)
      .trim()
      .toLowerCase()
    const id = title ? await backend.resolveLink(title) : noteId
    if (!id) return []
    const headings = await backend.noteHeadings(id)
    return headings
      .filter((h) => h.toLowerCase().includes(prefix))
      .map((heading) => ({ title, heading }))
  }

  /** Scrolls to a heading by its text, after following a [[Note#Heading]] link. */
  function scrollToHeading(text: string) {
    const wanted = text.trim().toLowerCase()
    const found = [...element.querySelectorAll('h1, h2, h3, h4, h5, h6')].find(
      (h) => h.textContent?.trim().toLowerCase() === wanted,
    )
    found?.scrollIntoView({ block: 'start', behavior: 'smooth' })
  }

  /** The heading whose GitHub anchor this is, scrolled to. */
  function scrollToAnchor(anchor: string) {
    const wanted = anchor.toLowerCase()
    const found = [...element.querySelectorAll('h1, h2, h3, h4, h5, h6')].find(
      (h) => headingSlug(h.textContent ?? '') === wanted,
    )
    found?.scrollIntoView({ block: 'start', behavior: 'smooth' })
  }

  /** The lines a selection spans in the window, for a dialog to leave in view. */
  function selectionBox(current: Editor): Around {
    const { from, to } = current.state.selection
    const start = current.view.coordsAtPos(from)
    return { top: start.top, bottom: current.view.coordsAtPos(to).bottom, left: start.left }
  }

  async function promptLink() {
    if (!editor) return
    const current = editor.getAttributes('link').href as string | undefined
    const around = selectionBox(editor)
    // nothing selected and no link here: the text to show is asked too, a
    // link set on nothing would only take the next letter typed
    if (!current && editor.state.selection.empty) {
      const asked = await overlay.askLink(
        t('editor.linkText'),
        t('editor.linkAddress'),
        'https://',
        around,
      )
      if (!asked || !editor) return
      const href = linkAddress(asked.href)
      if (!href || href === 'https://') return
      if (!editor.can().setLink({ href })) {
        toasts.push(t('editor.link'), linkRefused())
        return
      }
      editor
        .chain()
        .focus()
        .insertContent({
          type: 'text',
          text: asked.text.trim() || href,
          marks: [{ type: 'link', attrs: { href } }],
        })
        // what is typed next is plain text again
        .command(({ tr }) => {
          tr.setStoredMarks([])
          return true
        })
        .run()
      return
    }
    const asked = await overlay.askText(t('editor.linkPrompt'), current ?? 'https://', around)
    if (asked === null || !editor) return
    const href = asked === '' ? '' : linkAddress(asked)
    if (href === '') editor.chain().focus().unsetLink().run()
    else if (!editor.chain().focus().extendMarkRange('link').setLink({ href }).run())
      toasts.push(t('editor.link'), linkRefused())
  }

  /** The plain text of the paste being read. */
  let pastedPlain = ''
  /** Ctrl+Shift+V is being pressed: the text goes in as it is written. */
  let pasteAsText = false
  let stopDrops: (() => void) | null = null
  // the table and image bars are placed from the page's boxes: a narrower
  // or wider note (the window, the pane divider) moves them without a
  // transaction
  const resized = new ResizeObserver(() => (tick += 1))
  onMount(async () => {
    resized.observe(element)
    if (backend.native && !MOBILE && !loose)
      void getCurrentWebview()
        .onDragDropEvent(({ payload }) => {
          if (payload.type !== 'drop') return
          // the system gives device pixels, the page's own size setting zooms it
          const scale = window.devicePixelRatio
          void dropFromSystem(payload.position.x / scale, payload.position.y / scale)
        })
        .then((stop) => (destroyed ? stop() : (stopDrops = stop)))
    if (!loose) for (const file of await backend.attachmentFiles(noteId)) remember(file)
    window.addEventListener(FILES_CHANGED, lookAgain)
    if (TOUCH) window.addEventListener('resize', keepCaret)
    editor = new Editor({
      element,
      extensions: [
        // a phone draws its caret with its own handle
        ...(TOUCH ? [] : [SmoothTyping]),
        ...createExtensions({
          resolveSrc,
          webImage: () => t('editor.webImage'),
          keys: keyBindings(),
          autoLists: prefs.autoLists,
          // a phone keyboard has no quick way to a horizontal line, a desktop
          // one types dashes it means as dashes
          dashRule: HANDHELD,
          emojiShortcodes: prefs.emojiShortcodes,
          arrow: prefs.arrow,
          placeholder: () => t('note.bodyPlaceholder'),
          codeLabels: {
            picker: () => t('editor.codeLanguage'),
            plain: () => t('editor.plainText'),
          },
          wiki: {
            suggest: suggestLinks,
            onSuggest: (event) => {
              if (event.phase === 'key') return suggestRef?.key(event.key) ?? false
              suggest = event.phase === 'exit' ? null : event
              return false
            },
          },
        }),
      ],
      content: markdown,
      contentType: 'markdown',
      editorProps: {
        attributes: {
          class: 'prose',
          'aria-label': t('editor.label'),
          // off unless chosen. On a phone or tablet, never: the system
          // spells, and a tap on an unknown word opens its spelling popup
          // instead of the usual selection
          spellcheck: prefs.spellcheck && !HANDHELD ? 'true' : 'false',
        },
        scrollMargin: { top: 5, bottom: CLEAR_BELOW, left: 5, right: 5 },
        scrollThreshold: { top: 0, bottom: CLEAR_BELOW, left: 0, right: 0 },
        // Ctrl+C and Ctrl+X on a selected image of the note put the picture
        // itself on the clipboard, as the menu's Copy and Cut do
        handleDOMEvents: {
          copy: (view, event) => copySelectedImage(view.state.selection, event, false),
          cut: (view, event) => copySelectedImage(view.state.selection, event, true),
          keydown: (_view, event) => {
            pasteAsText = event.shiftKey && event.key.toLowerCase() === 'v'
            return false
          },
          keyup: () => {
            pasteAsText = false
            return false
          },
          // kept for transformPastedHTML, which is given the HTML alone
          paste: (_view, event) => {
            pastedPlain = event.clipboardData?.getData('text/plain') ?? ''
            return false
          },
          // links are followed by handleClick and handleClickOn: the page
          // would go to a wiki link's `#` address, and open a web one again
          // on Ctrl+click
          click: (_view, event) => {
            if ((event.target as Element | null)?.closest?.('a')) event.preventDefault()
            return false
          },
        },
        clipboardTextParser: (text, at) => pastedText(text, at, prefs.evenLines),
        clipboardTextSerializer: (slice) => copiedText(slice, prefs.evenLines),
        transformPastedHTML: (html) => (prefs.evenLines ? withBlankLines(html, pastedPlain) : html),
        handlePaste: (view, event) => {
          const data = event.clipboardData
          const files = filesOf(data)
          if (files.length > 0) {
            void insertFiles(files)
            return true
          }
          const text = data?.getData('text/plain') ?? ''
          // a form feed or vertical tab (text copied from a PDF) would be
          // dropped and run pages together: pasted as line breaks instead
          if (/[\f\v]/.test(text)) {
            view.pasteText(text.replace(/[\f\v]/g, '\n'))
            return true
          }
          // put in here: after a paste of its own the editor still turns
          // `**bold**` into bold. A code block takes any text as it is
          const at = view.state.selection.$from
          if (pasteAsText && text && !at.parent.type.spec.code) {
            view.dispatch(
              view.state.tr
                .replaceSelection(pastedText(text, at, prefs.evenLines))
                .scrollIntoView(),
            )
            return true
          }
          // a copied image file or picture the page gets only as a path, or not
          // at all: the app reads it from the system clipboard instead
          if (backend.native && data && copiedImage(data, text)) {
            void pasteFromSystem(text)
            return true
          }
          // a copy from a note carries its exact content, and a code block keeps text as is
          if (event.clipboardData?.getData('text/html').includes('data-pm-slice')) return false
          if (at.parent.type.spec.code) return false
          if (!editor || !looksLikeMarkdown(text)) return false
          const written =
            prefs.evenLines && editor.markdown ? keepBlankLines(text, editor.markdown) : text
          editor.commands.insertContent(written, { contentType: 'markdown' })
          return true
        },
        handleDrop: (view, event) => {
          const linked = loose ? null : droppedNote(event)
          if (linked) {
            event.preventDefault()
            const at = view.posAtCoords({ left: event.clientX, top: event.clientY })?.pos
            if (at !== undefined && linked !== noteId) void linkNote(linked, at)
            return true
          }
          const files = [...(event.dataTransfer?.files ?? [])]
          if (files.length === 0) return false
          event.preventDefault()
          const at = view.posAtCoords({ left: event.clientX, top: event.clientY })?.pos
          void insertFiles(files, at)
          return true
        },
        handleClick: (view, pos, event) => {
          const target = event.target as HTMLElement | null
          // a tap beside or under images alone on their line writes on the
          // next line, not next to them
          // under the last block, in the editor's own room below the text:
          // as a tap under the note
          const last = view.dom.lastElementChild
          if (last && event.clientY > last.getBoundingClientRect().bottom) {
            writeAtEnd()
            return true
          }
          const at = view.state.doc.resolve(pos)
          if (!target?.closest('.image-view') && imagesOnly(at.parent)) {
            writeAfter(at.after())
            return true
          }
          const link = target?.closest('a')
          const href = link?.getAttribute('href') ?? ''
          // a link to a heading of this note, `#its-anchor` as GitHub writes it
          if (href.startsWith('#') && href.length > 1) {
            event.preventDefault()
            scrollToAnchor(decoded(href.slice(1)))
            return true
          }
          // a web or mail link opens outside once asked, and the note stays
          // where it is: a link's text can say something else than its
          // address. Ctrl+click is meant, it opens at once
          if (/^(https?|mailto):/i.test(href)) {
            event.preventDefault()
            const open = () =>
              backend
                .openLink(href)
                .catch((err: unknown) => toasts.push(t('editor.link'), shownError(err, 'LINK')))
            if (event.ctrlKey || event.metaKey) void open()
            else
              void overlay
                .ask(t('editor.openLinkAsk', { address: href }), { confirmLabel: t('menu.open') })
                .then((yes) => {
                  if (yes) void open()
                })
            return true
          }
          if (!href.startsWith(ATTACHMENT_PREFIX)) return false
          const file = files.get(decoded(href.slice(ATTACHMENT_PREFIX.length)))
          if (!file) return false
          event.preventDefault()
          fileMenu(event, file)
          return true
        },
        handleClickOn: (_view, _pos, node, _nodePos, event) => {
          if (node.type.name !== 'wikiLink') return false
          event.preventDefault()
          save()
          const { target, heading } = node.attrs as { target: string; heading: string | null }
          // a link to a heading of this same note only scrolls
          if (!target && heading) return (scrollToHeading(heading), true)
          void onopenlink(target, heading).then((found) => {
            if (found || loose) return
            void overlay
              .ask(t('editor.createLinked', { title: target }), { confirmLabel: t('menu.create') })
              .then((yes) => {
                if (yes) void workspace.create({ title: target })
              })
          })
          return true
        },
      },
      onUpdate: ({ transaction }) => {
        if (!transaction.getMeta(REMOTE)) scheduleSave()
      },
      onTransaction: ({ editor: current, transaction }) => {
        if (destroyed) return
        const finding = findKey.getState(current.state)
        if (finding && finding !== reported) {
          reported = finding
          onfound?.(finding.found.length, finding.current)
        }
        // focus moving elsewhere (a screen drawn in its place focusing its
        // field) blurs the editor while Svelte draws: count it just after
        if (transaction.getMeta('blur') || transaction.getMeta('focus')) {
          queueMicrotask(() => {
            if (!destroyed) tick += 1
          })
        } else tick += 1
      },
      onFocus: () => {
        placed = true
      },
      // a blur can come while Svelte draws another screen: saved just after,
      // and a destroyed editor was saved by its teardown already
      onBlur: () =>
        queueMicrotask(() => {
          if (!destroyed) save()
        }),
    })
    // needs the schema, which the editor's own options are read before
    editor.view.setProps({
      clipboardSerializer: evenSerializer(editor.schema, () => prefs.evenLines),
    })
    // plugins such as the trailing paragraph adjust the document on its first
    // transaction, run that now so a click is not taken for an edit
    editor.view.dispatch(editor.state.tr.setMeta('addToHistory', false))
    opened = editor.state.doc
    shown = markdown
    if (workspace.pendingHeading) {
      scrollToHeading(workspace.pendingHeading)
      workspace.pendingHeading = null
    }
    workspace.serializeEditor = save
    if (start) {
      focusStart()
      onstart?.()
    }
  })

  /** A right click outside the selection takes the word under the pointer,
   * so bold, copy and the rest act on it; between words, the caret goes
   * there. */
  function selectWordAt(current: Editor, event: MouseEvent) {
    const at = current.view.posAtCoords({ left: event.clientX, top: event.clientY })
    if (!at) return
    const { from, to } = current.state.selection
    if (from !== to && at.pos >= from && at.pos <= to) return
    const spot = current.state.doc.resolve(at.pos)
    const text = spot.parent.textBetween(0, spot.parent.content.size, undefined, ' ')
    const offset = spot.parentOffset
    const word = /[\p{L}\p{N}_'’-]/u
    let start = offset
    let end = offset
    while (start > 0 && word.test(text[start - 1] ?? '')) start -= 1
    while (end < text.length && word.test(text[end] ?? '')) end += 1
    const base = spot.start()
    current.view.dispatch(
      current.state.tr.setSelection(
        TextSelection.create(current.state.doc, base + start, base + end),
      ),
    )
  }

  /** Text editing items plus formatting, in place of the webview menu. */
  function editorMenu(event: MouseEvent) {
    const field = (event.target as HTMLElement).closest<HTMLElement>('[contenteditable=true]')
    const current = editor
    if (!current || !field) return
    // an image of the note: its file's actions first
    const image = event.target instanceof HTMLImageElement ? fileOfImage(event.target) : undefined
    // a long touch on text is the phone's: selection handles, copy and paste
    if (!image && overlay.byTouch) return
    if (image) {
      // the image is selected, so cut and copy take it as they take text
      const at = current.view.posAtCoords({ left: event.clientX, top: event.clientY })?.inside ?? -1
      if (at >= 0 && current.state.doc.nodeAt(at)?.type.name === 'image')
        current.view.dispatch(
          current.state.tr.setSelection(NodeSelection.create(current.state.doc, at)),
        )
    } else selectWordAt(current, event)
    const chain = () => current.chain().focus()
    overlay.openMenu(event, [
      ...(image ? [...fileItems(image), SEPARATOR] : []),
      ...(image ? imageItems(current, image, field) : textItems(field)),
      SEPARATOR,
      { label: t('editor.bold'), icon: 'bold', run: () => chain().toggleBold().run() },
      { label: t('editor.italic'), icon: 'italic', run: () => chain().toggleItalic().run() },
      { label: t('editor.strike'), icon: 'strike', run: () => chain().toggleStrike().run() },
      { label: t('editor.link'), icon: 'link', run: () => void promptLink() },
    ])
  }

  onDestroy(() => {
    if (workspace.serializeEditor === save) workspace.serializeEditor = null
    save()
    window.removeEventListener(FILES_CHANGED, lookAgain)
    window.removeEventListener('resize', keepCaret)
    destroyed = true
    stopDrops?.()
    resized.disconnect()
    editor?.destroy()
  })

  const selectedImage = $derived.by(() => {
    void tick
    const selection = editor?.state.selection
    return selection instanceof NodeSelection && selection.node.type.name === 'image'
      ? selection
      : null
  })

  let imageBar: HTMLDivElement | undefined = $state()
  const imageBarStyle = $derived.by(() => {
    void tick
    if (!selectedImage || !editor) return ''
    const dom = editor.view.nodeDOM(selectedImage.from) as HTMLElement | null
    const box = dom?.getBoundingClientRect()
    const host = element?.getBoundingClientRect()
    if (!box || !host) return ''
    // above the image, or just inside its top edge when the toolbar is in the way
    const top = box.top - host.top - 44
    // kept inside the note on its right too
    const room = host.width - (imageBar?.getBoundingClientRect().width ?? 0)
    const left = Math.max(0, Math.min(box.left - host.left, room))
    const zoom = pageZoom()
    return `top:${(top < 0 ? box.top - host.top + 8 : top) / zoom}px;left:${left / zoom}px`
  })

  const WRAP_ICONS: Record<Wrap, IconName> = {
    inline: 'layoutInline',
    left: 'layoutLeft',
    right: 'layoutRight',
    center: 'layoutCenter',
    full: 'layoutFull',
  }
</script>

<div class="editor">
  {#if editor && toolbar}
    <Toolbar
      {editor}
      {tick}
      onlink={promptLink}
      onimage={loose ? undefined : () => fileInput.click()}
    />
  {/if}
  <!-- a table or code scrolled sideways moves what the bars are placed by -->
  <div
    class="surface"
    bind:this={element}
    style:--leading={LEADING[prefs.lineSpacing]}
    data-even-spacing={prefs.evenLines ? '' : undefined}
    oncontextmenu={editorMenu}
    onscrollcapture={() => (tick += 1)}
    role="presentation"
  >
    {#if selectedImage && editor}
      <div
        class="image-bar"
        bind:this={imageBar}
        style={imageBarStyle}
        role="toolbar"
        aria-label={t('editor.imageLayout')}
      >
        {#each WRAPS as wrap (wrap)}
          <button
            class="icon-btn"
            aria-label={t(`editor.wrap_${wrap}`)}
            title={t(`editor.wrap_${wrap}`)}
            aria-pressed={selectedImage.node.attrs.wrap === wrap}
            onclick={() => editor && setImageLayout(editor, selectedImage.from, { wrap })}
          >
            <Icon name={WRAP_ICONS[wrap]} size={16} />
          </button>
        {/each}
      </div>
    {/if}
    {#if editor}
      <TableTools {editor} {tick} />
    {/if}
  </div>
  {#if suggest && suggest.phase !== 'key' && suggest.phase !== 'exit'}
    <WikiSuggest bind:this={suggestRef} props={suggest.props} />
  {/if}
  <input
    bind:this={fileInput}
    type="file"
    accept="image/*"
    multiple
    hidden
    onchange={(e) => {
      void insertFiles([...(e.currentTarget.files ?? [])])
      e.currentTarget.value = ''
    }}
  />
</div>

<style>
  .editor {
    position: relative;
  }
  /* room for the toolbar fixed at the bottom on touch screens */
  @media (pointer: coarse) {
    .editor {
      padding-bottom: 72px;
    }
  }
  .surface {
    position: relative;
  }
  .image-bar {
    position: absolute;
    z-index: 5;
    display: flex;
    gap: 2px;
    padding: 2px;
    background: var(--color-surface-2);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-popover);
  }
</style>
