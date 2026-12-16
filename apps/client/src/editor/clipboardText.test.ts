// SPDX-License-Identifier: AGPL-3.0-or-later
import { Editor } from '@tiptap/core'
import { afterEach, describe, expect, it } from 'vitest'
import { copiedText, evenSerializer, pastedText, withBlankLines } from './clipboardText'
import { createExtensions } from './extensions'
import { keepBlankLines } from './pasteMarkdown'
import { savedMarkdown } from './savedMarkdown'

let editor: Editor

function note(content = '', even = true) {
  editor = new Editor({
    element: document.createElement('div'),
    extensions: createExtensions(),
    content,
    contentType: 'markdown',
    editorProps: {
      clipboardTextParser: (text, at) => pastedText(text, at, even),
      clipboardTextSerializer: (slice) => copiedText(slice, even),
    },
  })
  return editor
}

function copyAll() {
  editor.commands.selectAll()
  return editor.view.serializeForClipboard(editor.state.selection.content()).text
}

/** The note as it opens again after a save. */
function reopened() {
  const manager = editor.markdown
  if (!manager) throw new Error('no markdown')
  return savedMarkdown(manager, editor.getJSON()).markdown
}

afterEach(() => editor.destroy())

const TEXTS = [
  'Milk\nEggs',
  'Dear Anna,\n\nThe posts arrive on Friday.\nCall me before.\n\n\nMarc',
  '\nAn empty line first',
  '    four spaces in\nback to the edge',
]

describe('plain text through a note', () => {
  it.each(TEXTS)('comes back out as it went in: %j', (text) => {
    note().view.pasteText(text)
    expect(copyAll()).toBe(text)
  })

  it.each(TEXTS)('is the same once the note was saved and opened: %j', (text) => {
    note().view.pasteText(text)
    const saved = reopened()
    editor.destroy()
    note(saved)
    expect(copyAll()).toBe(text)
  })

  it('keeps its lines without even line spacing', () => {
    const text = 'Dear Anna,\n\nThe posts arrive on Friday.\nCall me before.\n\nMarc'
    note('', false).view.pasteText(text)
    expect(editor.getHTML()).toContain('Friday.<br>Call')
    expect(copyAll()).toBe(text)
  })

  it('reads Windows line ends', () => {
    note().view.pasteText('Milk\r\n\r\nEggs')
    expect(copyAll()).toBe('Milk\n\nEggs')
  })
})

describe('copying out of a note', () => {
  it.each([
    ['a list', '- milk\n- eggs\n  - brown ones', '- milk\n- eggs\n  - brown ones'],
    ['a numbered list', '3. first\n4. second', '3. first\n4. second'],
    ['tasks', '- [ ] call\n- [x] pay', '- [ ] call\n- [x] pay'],
    ['a table', '| a | b |\n| --- | --- |\n| 1 | 2 |', 'a\tb\n1\t2'],
    ['a title', '# Plan\n\nFirst', 'Plan\nFirst'],
    ['a link to a note', 'see [[Garden log]]', 'see Garden log'],
    ['code', '```js\nlet a\n\nlet b\n```', 'let a\n\nlet b'],
  ])('writes %s with no empty line added', (_name, markdown, text) => {
    note(markdown)
    expect(copyAll().trimEnd()).toBe(text)
  })

  it('leaves the marker out for words of one item', () => {
    note('- brown eggs')
    editor.commands.setTextSelection({ from: 3, to: 8 })
    const { text } = editor.view.serializeForClipboard(editor.state.selection.content())
    expect(text).toBe('brown')
  })

  it('gives other apps paragraphs with no room around them', () => {
    note('a\n\n\n\nb')
    let even = true
    const serializer = evenSerializer(editor.schema, () => even)
    const box = document.createElement('div')
    box.append(serializer.serializeFragment(editor.state.doc.content))
    expect(box.innerHTML).toBe(
      '<p style="margin:0">a</p><p style="margin:0"><br></p><p style="margin:0">b</p>'.replaceAll(
        'margin:0',
        box.querySelector('p')?.getAttribute('style') ?? '',
      ),
    )
    even = false
    box.replaceChildren(serializer.serializeFragment(editor.state.doc.content))
    expect(box.innerHTML).toBe('<p>a</p><p></p><p>b</p>')
  })
})

describe('pasted HTML', () => {
  const pasted = (html: string, text: string) => {
    note().view.pasteHTML(withBlankLines(html, text))
    return copyAll()
  }

  it('keeps the empty lines a page draws as room', () => {
    expect(pasted('<p>One</p><p>Two</p>', 'One\n\nTwo')).toBe('One\n\nTwo')
  })

  it('adds none where the lines are next to each other', () => {
    expect(pasted('<p>One</p><p>Two</p><p>Three</p>', 'One\nTwo\n\nThree')).toBe(
      'One\nTwo\n\nThree',
    )
  })

  it('keeps those written as empty elements', () => {
    const html = '<div>One</div><div><br></div><div>Two</div>'
    expect(pasted(html, 'One\n\nTwo')).toBe('One\n\nTwo')
  })

  it('leaves a copy from a note alone', () => {
    const html = '<p data-pm-slice="1 1 []">One</p><p>Two</p>'
    note()
    expect(withBlankLines(html, 'One\n\nTwo')).toBe(html)
  })
})

describe('pasted Markdown', () => {
  it('keeps the empty lines between blocks and not those inside', () => {
    note()
    const manager = editor.markdown
    if (!manager) throw new Error('no markdown')
    const text = '# Plan\n\nFirst\n\n- one\n\n- two\n\n\nLast\n'
    editor.commands.insertContent(keepBlankLines(text, manager), { contentType: 'markdown' })
    expect(copyAll().trimEnd()).toBe('Plan\n\nFirst\n\n- one\n- two\n\n\nLast')
  })

  it('keeps them in a long text read in parts', () => {
    note()
    const manager = editor.markdown
    if (!manager) throw new Error('no markdown')
    const lines = Array.from({ length: 400 }, (_, i) => `Entry ${i} with **bold** words in it`)
    const kept = keepBlankLines(lines.join('\n\n'), manager)
    expect(kept.split('\n\n\n\n')).toEqual(lines)
  })
})
