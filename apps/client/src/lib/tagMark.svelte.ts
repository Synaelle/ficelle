// SPDX-License-Identifier: AGPL-3.0-or-later
// How a folder's path reads, "projects › garden". A folder is kept as a
// tag (backend/types.ts).

/** A folder's whole path. */
export function tagLabel(name: string): string {
  return name.split('/').join(' › ')
}

/** A folder's own name, as the sidebar tree shows it. */
export function tagLeaf(name: string): string {
  return name.slice(name.lastIndexOf('/') + 1)
}

/** The folder holding this one, empty at the top. */
export function tagParent(name: string): string {
  const at = name.lastIndexOf('/')
  return at < 0 ? '' : name.slice(0, at)
}
