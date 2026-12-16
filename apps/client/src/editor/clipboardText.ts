// SPDX-License-Identifier: AGPL-3.0-or-later
// Text going in and out of a note through the clipboard, with its lines kept.
// ProseMirror folds any run of line breaks into one on the way in, and puts
// an empty line between any two blocks on the way out, list items included.
//
// With even line spacing a paragraph is a line: an empty line of the text is
// an empty paragraph, and two paragraphs are copied one line break apart.
// Without it the room drawn between two paragraphs is the empty line, so a
// single line break stays inside its paragraph.

import { DOMSerializer, Fragment, Slice, type Node, type ResolvedPos } from '@tiptap/pm/model'
import { getTextSerializersFromSchema } from '@tiptap/core'

const linesOf = (text: string) => text.replace(/\r\n?/g, '\n').split('\n')

/** Four columns at a line start are a code block in Markdown: the note would
 * come back with one, so such room is kept as spaces that do not break. */
const keepIndent = (line: string) =>
  line.replace(/^[ \t]+/, (room) => {
    const spaces = room.replace(/\t/g, '    ')
    return spaces.length < 4 ? spaces : ' '.repeat(spaces.length)
  })

/** Plain text as a piece of a note. */
export function pastedText(text: string, at: ResolvedPos, even: boolean): Slice {
  const { schema } = at.doc.type
  const { paragraph, hardBreak } = schema.nodes
  if (!paragraph) return Slice.empty
  const marks = at.marks()
  const words = (line: string) => (line ? [schema.text(keepIndent(line), marks)] : [])
  const lines = linesOf(text)
  const blocks = even
    ? lines.map((line) => paragraph.create(null, words(line)))
    : lines
        .join('\n')
        .split('\n\n')
        .map((part) =>
          paragraph.create(
            null,
            part
              .split('\n')
              .flatMap((line, index) =>
                index > 0 && hardBreak ? [hardBreak.create(), ...words(line)] : words(line),
              ),
          ),
        )
  return new Slice(Fragment.from(blocks), 1, 1)
}

type Serializers = ReturnType<typeof getTextSerializersFromSchema>

/** The text an item drawn as one piece stands for: a link to a note, math. */
const atomText = (node: Node, parent: Node, serializers: Serializers) =>
  serializers[node.type.name]?.({ node, pos: 0, parent, index: 0, range: { from: 0, to: 0 } }) ?? ''

/** The text of what one paragraph, heading or code block holds. */
function inlineText(node: Node, serializers: Serializers): string {
  let text = ''
  node.forEach((child) => {
    text += child.text ?? atomText(child, node, serializers)
  })
  return node.type.spec.code ? text : text.replace(/^\u00a0+/, (room) => ' '.repeat(room.length))
}

function listText(list: Node, serializers: Serializers, gap: string): string {
  const first = Number(list.attrs.start ?? 1)
  const items: string[] = []
  list.forEach((item, _pos, index) => {
    const marker =
      list.type.name === 'orderedList'
        ? `${first + index}. `
        : item.type.name === 'taskItem'
          ? `- [${item.attrs.checked ? 'x' : ' '}] `
          : '- '
    const [line = '', ...rest] = blocksText(item.content, serializers, gap, true).split('\n')
    const room = ' '.repeat(marker.startsWith('-') ? 2 : marker.length)
    items.push([marker + line, ...rest.map((more) => (more ? room + more : more))].join('\n'))
  })
  return items.join('\n')
}

function blocksText(
  content: Fragment,
  serializers: Serializers,
  gap: string,
  tight = false,
): string {
  const blocks: string[] = []
  content.forEach((node) => {
    if (node.isTextblock) blocks.push(inlineText(node, serializers))
    else if (/List$/.test(node.type.name)) blocks.push(listText(node, serializers, gap))
    else if (node.type.name === 'tableRow') {
      const cells: string[] = []
      node.forEach((cell) => cells.push(blocksText(cell.content, serializers, ' ', true)))
      blocks.push(cells.join('\t'))
    } else if (node.type.name === 'horizontalRule') blocks.push('---')
    else if (node.isLeaf) blocks.push(atomText(node, node, serializers))
    else blocks.push(blocksText(node.content, serializers, gap, node.type.name === 'table'))
  })
  return blocks.join(tight ? '\n' : gap)
}

/** A copied piece of a note as plain text. */
export function copiedText(slice: Slice, even: boolean): string {
  const first = slice.content.firstChild
  if (!first) return ''
  const serializers = getTextSerializersFromSchema(first.type.schema)
  // words picked inside one list item are those words, not a list
  let content = slice.content
  let open = Math.min(slice.openStart, slice.openEnd)
  while (open > 0 && content.childCount === 1 && content.firstChild?.isBlock) {
    if (content.firstChild.isTextblock) break
    content = content.firstChild.content
    open--
  }
  const inItems = /Item$/.test(content.firstChild?.type.name ?? '')
  return blocksText(
    inItems && content.childCount > 1 ? slice.content : content,
    serializers,
    even ? '\n' : '\n\n',
  )
}

/** Writes a copy as HTML with the lines as close as the note shows them:
 * other apps draw room around every paragraph that does not say otherwise,
 * and leave out an empty one. `even` is asked at each copy, the setting can
 * change while the note is open. */
export function evenSerializer(schema: Node['type']['schema'], even: () => boolean): DOMSerializer {
  const nodes = DOMSerializer.nodesFromSchema(schema)
  return new DOMSerializer(
    {
      ...nodes,
      paragraph: (node) => {
        if (!even()) return nodes.paragraph?.(node) ?? ['p', 0]
        return node.childCount > 0
          ? ['p', { style: 'margin:0' }, 0]
          : ['p', { style: 'margin:0' }, ['br']]
      },
    },
    DOMSerializer.marksFromSchema(schema),
  )
}

const BLOCKS = 'p,h1,h2,h3,h4,h5,h6,ul,ol,pre,blockquote,table,div'
const folded = (text: string) => text.replace(/\s+/g, ' ').trim()

/**
 * Pasted HTML with the empty lines its plain text has. A page separates its
 * paragraphs with room the HTML does not carry, or with empty elements the
 * editor skips. The plain text beside it says where the empty lines were.
 */
export function withBlankLines(html: string, text: string): string {
  if (html.includes('data-pm-slice') || !/\n[^\S\n]*\r?\n/.test(text)) return html
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const lines = linesOf(text).map(folded)
  let at = 0
  for (const block of doc.body.querySelectorAll<HTMLElement>(BLOCKS)) {
    if (block.matches('div') && block.querySelector(BLOCKS)) continue
    if (block.parentElement?.closest('li,td,th,pre,blockquote')) continue
    const start = folded(
      (block.querySelector('li,td,th') ?? block).textContent.trim().split('\n')[0] ?? '',
    ).slice(0, 40)
    if (!start) continue
    const found = lines.findIndex((line, index) => index >= at && line.includes(start))
    if (found < 0) continue
    let blank = 0
    while (found - blank - 1 >= at && lines[found - blank - 1] === '') blank++
    at = found + 1
    let before = block.previousElementSibling
    while (before && !folded(before.textContent) && before.matches('p,div,br')) {
      const empty = before
      before = before.previousElementSibling
      empty.remove()
    }
    if (found === blank) continue
    for (; blank > 0; blank--) block.before(doc.createElement('p'))
  }
  return doc.body.innerHTML
}
