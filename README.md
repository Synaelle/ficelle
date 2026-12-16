<p align="center">
  <img src="packages/ui/brand/app-icon-transparent.svg" alt="" width="120">
</p>

<h1 align="center">Ficelle</h1>

<p align="center">A lightweight, private notes app for your computer and your phone.</p>

<p align="center">
  <a href="https://ficelle.synaelle.com"><picture><source media="(prefers-color-scheme: dark)" srcset="packages/ui/brand/badges/download-dark.png"><img src="packages/ui/brand/badges/download-light.png" alt="Download from the website" height="54"></picture></a>
  <a href="https://github.com/Synaelle/ficelle/releases/latest"><picture><source media="(prefers-color-scheme: dark)" srcset="packages/ui/brand/badges/github-dark.png"><img src="packages/ui/brand/badges/github-light.png" alt="All versions on GitHub" height="54"></picture></a>
  <a href="https://apps.obtainium.imranr.dev/redirect?r=obtainium://add/https://github.com/Synaelle/ficelle"><picture><source media="(prefers-color-scheme: dark)" srcset="packages/ui/brand/badges/obtainium-dark.png"><img src="packages/ui/brand/badges/obtainium-light.png" alt="Get it on Obtainium" height="54"></picture></a>
</p>

On Android, Ficelle is also in [my F-Droid repository](https://github.com/Synaelle/fdroid#readme).

# Android installation

> [!WARNING]
> Google is starting to block Android apps whose developer has not registered with it, even when you download them outside the Play Store. Ficelle is not registered, so your phone may refuse to install or update it.

You can allow it once in your phone's settings.

1. Turn on Developer options. On most phones, open About phone in Settings and tap Build number seven times.
2. In Settings, open System, then Developer options, and turn on Allow apps from unverified developers.
3. Follow the steps on screen, which can include a restart, then wait 24 hours.
4. Choose to allow these apps indefinitely. If you choose seven days, updates stop installing after that.
5. Open the APK and tap Install anyway.

Installing from a computer with `adb install` works without the wait. Google explains the setting on [its help page](https://support.google.com/android/answer/17588095).

# Features

- Notes are [Markdown](docs/markdown.md), with images that work like in a word processor.
- Every note keeps its earlier versions.
- Local sync between devices on the same network, with no account or server.
- Server sync from anywhere, through [your own server](docs/self-hosting-docker.md).

> [!WARNING]
> Server sync is changing a lot before 1.0, and things may break until then. Your notes stay on your devices and are not lost. If you can, wait for 1.0 before setting up a server.

# Building and contributing

See [Building Ficelle](docs/building.md) and [Contributing](CONTRIBUTING.md).
