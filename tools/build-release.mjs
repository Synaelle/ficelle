// SPDX-License-Identifier: AGPL-3.0-or-later
// Builds the desktop app with the release version and identity. A plain
// tauri build gives the dev identity, see crates/brand/build.rs.
// --preview keeps the release identity but labels it preview-{commit}, for
// using the app day to day while it is still in development.
// --portable builds the portable Windows exe (src-tauri/src/portable.rs),
// numbered like the release, copied to target/release/bundle/portable/.
// Build it after the installer: both use target/release/ficelle.exe. With
// --preview too it is a preview's portable exe, Ficelle_preview_x64_portable.exe.
// --unsigned builds the release without the updater's signed copy, for a
// test build without the key (the Linux workflow's manual runs).
// Anything after -- goes to tauri build, like --bundles appimage.
//
// tools/packed-app says which desktop app is packed, for every script and
// workflow: `client`, the one Tauri shows in the system's web view, or
// `desktop`, the one drawn with GPUI (apps/desktop). Both make the same files,
// under the same names and signed the same way, so each updates to the other.
// PACKED_APP takes its place for one run.

import { spawnSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { releaseVersion } from './version.mjs'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const preview = process.argv.includes('--preview')
const portable = process.argv.includes('--portable')
const unsigned = process.argv.includes('--unsigned')
const dash = process.argv.indexOf('--')
const passed = dash > 0 ? process.argv.slice(dash + 1) : []
// a release installer comes with the signed copy the app updater downloads,
// tauri reads the key from here (the key itself or its file)
if (!preview && !portable && !unsigned && !process.env.TAURI_SIGNING_PRIVATE_KEY) {
  console.error('TAURI_SIGNING_PRIVATE_KEY is not set: the key that signs app updates')
  process.exit(1)
}
if (portable && process.platform !== 'win32') {
  console.error('the portable exe is built on Windows')
  process.exit(1)
}
const packed = process.env.PACKED_APP || readFileSync(join(root, 'tools/packed-app'), 'utf8').trim()
if (packed !== 'client' && packed !== 'desktop') {
  console.error(`tools/packed-app names no app: ${packed}`)
  process.exit(1)
}
const brand = JSON.parse(readFileSync(join(root, 'packages/brand/brand.json'), 'utf8'))
const windows = process.platform === 'win32'
const channel = {
  ...(preview ? { APP_PREVIEW: '1' } : { APP_RELEASE: '1' }),
  ...(portable ? { APP_PORTABLE: '1' } : {}),
}
// a preview is run straight from the exe, an installer would only slow it
// down; the portable exe is the exe itself
const bundle = preview || portable ? ['--no-bundle'] : []
const overlays = ['src-tauri/tauri.release.conf.json']
if (portable) overlays.push('src-tauri/tauri.portable.conf.json')
// a preview's yellow knot, so it is never taken for the release
if (preview) overlays.push('src-tauri/tauri.preview.conf.json')
// the preview overlay brings its own windows, without the portable exe's
// create: false: tauri would make the window with the system's webview
// folder (src-tauri/src/portable.rs). Merged after it, with create: false back
if (portable && preview) {
  const { windows } = JSON.parse(
    readFileSync(join(root, 'apps/client/src-tauri/tauri.preview.conf.json'), 'utf8'),
  ).app
  const file = join(root, 'target', 'portable-preview.conf.json')
  mkdirSync(dirname(file), { recursive: true })
  const app = { windows: windows.map((/** @type {object} */ w) => ({ ...w, create: false })) }
  writeFileSync(file, JSON.stringify({ app }))
  overlays.push(file)
}
// Linux: the window takes dropped files itself, as tauri.linux.conf.json says
// for other builds. Merged last, from the windows of the overlays above, so
// their titles stay
if (process.platform === 'linux') {
  const windows = overlays
    .map((file) => JSON.parse(readFileSync(join(root, 'apps/client', file), 'utf8')).app?.windows)
    .filter(Boolean)
    .at(-1)
  if (windows) {
    const file = join(root, 'target', 'linux-drop.conf.json')
    mkdirSync(dirname(file), { recursive: true })
    const app = {
      windows: windows.map((/** @type {object} */ w) => ({ ...w, dragDropEnabled: true })),
    }
    writeFileSync(file, JSON.stringify({ app }))
    overlays.push(file)
  }
}
if (unsigned) {
  // a file, not the JSON inline: the Windows shell drops its quotes
  const file = join(root, 'target', 'unsigned.conf.json')
  mkdirSync(dirname(file), { recursive: true })
  writeFileSync(file, JSON.stringify({ bundle: { createUpdaterArtifacts: false } }))
  overlays.push(file)
}

/**
 * Runs a step, and ends with it when it fails.
 * @param {string} program
 * @param {string[]} args
 */
function run(program, args) {
  const result = spawnSync(program, args, {
    stdio: 'inherit',
    // pnpm is pnpm.cmd on Windows, which only a shell finds by that name
    shell: windows && program === 'pnpm',
    env: { ...process.env, ...channel },
  })
  if (result.error) console.error(`${program}: ${result.error.message}`)
  if (result.status !== 0) process.exit(result.status ?? 1)
}

/** @param {string[]} args */
const tauri = (...args) => run('pnpm', ['--filter', '@app/client', 'tauri', ...args])
const configs = () => overlays.flatMap((file) => ['--config', file])

/** The program of apps/desktop, under the name the packages have it, then
 * the package that is asked for. */
function buildDesktop() {
  const slug = preview ? brand.preview.slug : brand.slug
  const release = join(root, 'target/release')
  const end = windows ? '.exe' : ''
  run('cargo', ['build', '--release', '--locked', '-p', 'desktop'])
  copyFileSync(join(release, `desktop${end}`), join(release, `${slug}${end}`))
  if (bundle.length) return
  const asked = passed[passed.indexOf('--bundles') + 1]
  if (asked === 'nsis') {
    // it needs no web view on the computer
    const file = join(root, 'target', 'desktop.conf.json')
    const skip = { bundle: { windows: { webviewInstallMode: { type: 'skip' } } } }
    writeFileSync(file, JSON.stringify(skip))
    overlays.push(file)
    // packs the program that is there, and signs the installer
    tauri('bundle', '--bundles', 'nsis', ...configs())
  } else if (asked === 'appimage') {
    // Tauri's own AppImage always has GTK in it
    const version = releaseVersion()
    run(join(root, 'tools/appimage/build.sh'), [join(release, slug), version])
    const arch = process.arch === 'arm64' ? 'aarch64' : 'amd64'
    const file = `${brand.displayName.replace(/ /g, '-')}_${version}_${arch}.AppImage`
    if (!unsigned)
      tauri('signer', 'sign', '--app-version', version, join(release, 'bundle/appimage', file))
  } else {
    console.error('say what to pack: -- --bundles nsis, or appimage')
    process.exit(1)
  }
}

if (packed === 'desktop') buildDesktop()
else tauri('build', ...configs(), ...bundle, ...passed)

if (portable) {
  const version = releaseVersion()
  const folder = join(root, 'target/release/bundle/portable')
  mkdirSync(folder, { recursive: true })
  const file = join(
    folder,
    `${brand.displayName}_${preview ? 'preview' : version}_x64_portable.exe`,
  )
  const slug = preview ? brand.preview.slug : brand.slug
  copyFileSync(join(root, 'target/release', `${slug}.exe`), file)
  console.log(`portable exe: ${file}`)
}
