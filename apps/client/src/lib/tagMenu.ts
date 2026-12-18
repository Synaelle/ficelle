// SPDX-License-Identifier: AGPL-3.0-or-later
// The menu of one folder, the same in the sidebar and in Manage folders.

import { TAG_COLORS, type Tag } from './backend'
import { t } from './i18n.svelte'
import { overlay, SEPARATOR, type MenuItem } from './overlay.svelte'
import { tagLabel, tagLeaf } from './tagMark.svelte'
import { tagWithin, workspace } from './workspace.svelte'

/** `rename` opens the place's own name field, `attempt` runs a change and
 * says a failure where the menu was opened, `unfold` shows the folders
 * inside once one is made there. */
export function tagMenuItems(
  tag: Tag,
  {
    rename,
    attempt,
    unfold,
  }: {
    rename: () => void
    attempt: (change: () => Promise<unknown>) => Promise<void>
    unfold?: () => void
  },
): MenuItem[] {
  const others = workspace.tags.filter((o) => !tagWithin(o.name, tag.name))

  async function newInside() {
    const name = await overlay.askText(t('folders.newInside', { name: tagLeaf(tag.name) }))
    if (!name?.trim()) return
    unfold?.()
    await attempt(() => workspace.createTag(`${tag.name}/${name}`))
  }

  async function remove() {
    const yes = await overlay.ask(
      t('folders.confirmDelete', { name: tagLabel(tag.name), count: tag.noteCount }),
      { confirmLabel: t('folders.delete'), danger: true },
    )
    if (yes) await attempt(() => workspace.deleteTag(tag.id))
  }

  return [
    { label: t('folders.newInsideMenu'), icon: 'plus', run: () => void newInside() },
    { label: t('folders.rename'), icon: 'pencil', run: rename },
    {
      label: t('folders.merge'),
      icon: 'move',
      disabled: others.length === 0,
      items: others.map((other) => ({
        label: tagLabel(other.name),
        run: () => void attempt(() => workspace.renameTag(tag.id, other.name)),
      })),
    },
    {
      label: t('folders.colour'),
      icon: 'palette',
      items: [
        {
          label: t('folders.noColour'),
          checked: !tag.color,
          run: () => void attempt(() => workspace.setTagColor(tag.id, null)),
        },
        ...TAG_COLORS.map((color) => ({
          label: t(`folders.colour_${color}`),
          checked: tag.color === color,
          run: () => void attempt(() => workspace.setTagColor(tag.id, color)),
        })),
      ],
    },
    SEPARATOR,
    {
      label: t('folders.deleteFolder'),
      icon: 'trash',
      run: () => void remove(),
    },
  ]
}
