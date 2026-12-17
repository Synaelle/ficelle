# Android installation

Google is starting to block Android apps whose developer has not registered with it, even when you download them outside the Play Store. Ficelle is not registered, so your phone may refuse to install or update it.

You can allow it once in your phone's settings.

1. Turn on Developer options. On most phones, open About phone in Settings and tap Build number seven times.
2. In Settings, open System, then Developer options, and turn on Allow apps from unverified developers.
3. Follow the steps on screen, which can include a restart, then wait 24 hours.
4. Choose to allow these apps indefinitely. If you choose seven days, updates stop installing after that.
5. Open the APK and tap Install anyway.

Installing from a computer with `adb install` works without the wait. Google explains the setting on [its help page](https://support.google.com/android/answer/17588095).
