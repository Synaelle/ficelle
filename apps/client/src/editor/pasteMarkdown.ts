// SPDX-License-Identifier: AGPL-3.0-or-later
// ProseMirror pastes plain text as plain paragraphs, so Markdown copied from
// another app stayed as typed (`# Title`, `**bold**`). Text written in
// Markdown is inserted as Markdown instead.

import type { MarkdownManager } from '@tiptap/markdown'
import { markdownChunks } from './extensions/markdownFixes'

// a heading, a list item, a quote, a fence, a table row or a rule, at a line start
const BLOCK =
  /^ {0,3}(#{1,6}[ \t]|[-*+][ \t]|\d{1,9}[.)][ \t]|>|```|~~~|\|.*\|[ \t]*$|([-*_][ \t]*){3,}$)/m
// bold, strike, code, a link, an image or a link between notes, on one line
const INLINE =
  /\*\*[^*\n]+\*\*|__[^_\n]+__|~~[^~\n]+~~|`[^`\n]+`|!?\[[^\]\n]*\]\([^)\s]+\)|\[\[[^\]\n]+\]\]/

/** Whether pasted plain text is written in Markdown. */
export function looksLikeMarkdown(text: string): boolean {
  return BLOCK.test(text) || INLINE.test(text)
}

/**
 * `text` with each empty line between two blocks kept as an empty line of
 * the note. Markdown only takes one as the end of a block, and with even
 * line spacing nothing else shows where it was. Those inside a block (a
 * list, code) are left as they are.
 */
export function keepBlankLines(text: string, manager: MarkdownManager): string {
  const blocks: string[] = []
  // the parts are cut at an empty line, which is in neither
  let breaks = 0
  for (const chunk of markdownChunks(text.replace(/\r\n?/g, '\n'))) {
    for (const { raw } of manager.instance.lexer(chunk)) {
      const block = raw.replace(/^\n+|\n+$/g, '')
      breaks += /^\n*/.exec(raw)?.[0].length ?? 0
      if (!block) continue
      if (blocks.length > 0) for (; breaks > 1; breaks--) blocks.push('')
      blocks.push(block)
      breaks = /\n*$/.exec(raw)?.[0].length ?? 0
    }
    breaks = 2
  }
  return blocks.join('\n\n')
}
