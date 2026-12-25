# Building the Android APK

**These steps have not been run.** They are put together from the Tauri and Android documentation as it was on
2026-12-23. Stage [A0](roadmap.md#a0--it-builds) runs them and corrects this page. Until the changes in
[architecture.md](architecture.md#what-has-to-change-in-the-crate) are made, the build is expected to fail.

## Versions

| | |
|---|---|
| Minimum Android | 11 (API 30). [Why](library-and-streaming.md#permissions) |
| Target | API 36 at least, [Google Play's floor since 2026-08-31](https://support.google.com/googleplay/android-developer/answer/11926878). Tauri's template [now sets 37](https://v2.tauri.app/blog/tauri-2.12/) |
| Rust | 1.92 or later, for [Tauri 2.13](https://v2.tauri.app/blog/tauri-2.13/) |
| Node | 20 or later, as on desktop |
| NDK | r28 or later, which [aligns libraries to 16 KB by itself](https://developer.android.com/guide/practices/page-sizes) |

## Setting up, on Windows

Install [Android Studio](https://developer.android.com/studio). In its SDK Manager, install the SDK Platform,
Platform-Tools, Build-Tools, Command-line Tools and NDK (Side by side).

Then, in PowerShell, [as Tauri gives it](https://v2.tauri.app/start/prerequisites/):

```powershell
[System.Environment]::SetEnvironmentVariable("JAVA_HOME", "C:\Program Files\Android\Android Studio\jbr", "User")
[System.Environment]::SetEnvironmentVariable("ANDROID_HOME", "$env:LocalAppData\Android\Sdk", "User")
$VERSION = Get-ChildItem -Name "$env:LocalAppData\Android\Sdk\ndk" | Select-Object -Last 1
[System.Environment]::SetEnvironmentVariable("NDK_HOME", "$env:LocalAppData\Android\Sdk\ndk\$VERSION", "User")
```

Open a new terminal, and add the Rust targets:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
```

The first is every phone worth supporting. The second is the emulator. Tauri lists two more, `armv7` and `i686`,
which are left out until somebody turns up with a device that needs one.

## The project

Once, by whoever does A0:

```sh
npm install
npm run tauri android init
```

This writes an Android Studio project to `src-tauri/gen/android/`, which is committed. `.gitignore` covers
`gen/schemas/` only, so nothing hides it.

Android's settings go in `src-tauri/tauri.android.conf.json`, which Tauri
[merges over the main file](https://v2.tauri.app/reference/config/). The desktop's is not touched:

```json
{
  "bundle": {
    "android": { "minSdkVersion": 30 }
  }
}
```

The identifier stays `dev.auvyrix.player`. It cannot be changed after the first release: to Android, another
identifier is another app.

## Running it

```sh
npm run tauri android dev
```

on a phone with USB debugging on, or an emulator. The development server listens on `127.0.0.1:5273`
(`vite.config.ts`), which on a phone means the phone. If the page does not load, `adb reverse tcp:5273 tcp:5273`
joins the two.

An emulator is good for layout. It says nothing about audio routes, battery or heat.

The Rust log is in `logcat`:

```powershell
adb logcat | Select-String "auvyrix|AudioHardening"
```

## Icons

`python tools/gen_icons.py` has to learn [three new outputs](ui.md#brand) first: foreground, background and
one-colour. They go into `src-tauri/gen/android/app/src/main/res/`.

`npm run tauri icon` also [writes Android icons](https://v2.tauri.app/develop/icons/), from one square picture. It is
not used, since the mark would arrive already inside its tile, and it would replace the Windows icons that
the script makes.

## A test APK

```sh
npm run tauri android build -- --apk --debug --target aarch64
```

A debug APK is signed with a key that Android Studio makes, and installs over USB. The file is under
`src-tauri/gen/android/app/build/outputs/apk/`:

```sh
adb install -r <path to the .apk>
```

`*.apk` is in `.gitignore`. An APK is never committed.

## A release APK

### The signing key

Android accepts an update only when it is signed with the same key as the version installed. **Whoever loses this
key can never update the app again**, and whoever else has it can. It is made once, kept in two safe places, and is
never in the repository. [Tauri's instructions](https://v2.tauri.app/distribute/sign/android/):

```powershell
keytool -genkey -v -keystore $env:USERPROFILE\upload-keystore.jks -storetype JKS -keyalg RSA -keysize 2048 -validity 10000 -alias upload
```

`keytool` is in `C:\Program Files\Android\Android Studio\jbr\bin` if it is not on the path.

Then `src-tauri/gen/android/keystore.properties`:

```properties
password=<the password given to keytool>
keyAlias=upload
storeFile=C:\\Users\\<you>\\upload-keystore.jks
```

Before that file is made, these go into `.gitignore`:

```
src-tauri/gen/android/keystore.properties
*.jks
*.keystore
```

### Telling Gradle

In `src-tauri/gen/android/app/build.gradle.kts`, the one with a `buildTypes` block:

```kotlin
import java.io.FileInputStream
import java.util.Properties

android {
    signingConfigs {
        create("release") {
            val file = rootProject.file("keystore.properties")
            val keystore = Properties()
            if (file.exists()) keystore.load(FileInputStream(file))
            keyAlias = keystore["keyAlias"] as String?
            keyPassword = keystore["password"] as String?
            storeFile = (keystore["storeFile"] as String?)?.let { file(it) }
            storePassword = keystore["password"] as String?
        }
    }
    buildTypes {
        getByName("release") {
            signingConfig = signingConfigs.getByName("release")
        }
    }
}
```

Merge it into the blocks that are there. Do not add second ones.

### Building

```sh
npm run tauri android build -- --apk --target aarch64
```

The version comes from `tauri.conf.json`. Android also needs a number that only goes up, which Tauri makes as
[major × 1,000,000 + minor × 1,000 + patch](https://v2.tauri.app/distribute/google-play/): 2.5.0 is 2005000.

## Checking an APK

The tools are in `%LOCALAPPDATA%\Android\Sdk\build-tools\<version>\`.

| Check | How |
|---|---|
| Signed, with the right key | `apksigner verify --print-certs <apk>` |
| 16 KB pages | `zipalign -c -P 16 -v 4 <apk>` ends with "Verification successful" |
| Permissions | `aapt2 dump permissions <apk>` lists those in these documents and no others |
| Updates | Installs over the previous release with the library and settings still there |
| Third-party notices | Settings → General → Credits opens. Its list is made for the Windows build, so Android needs one of its own |

Google Play [requires 16 KB support](https://developer.android.com/guide/practices/page-sizes) from apps with native
code. Phones that use such pages need it wherever the APK came from.

## Giving it to people

| Where | Needs | |
|---|---|---|
| APK on GitHub Releases | The signing key. Possibly verification, below | **Proposed first** |
| F-Droid | A build from source on their servers. GPL-3.0 suits it | Worth asking about after A5 |
| Google Play | A developer account, an AAB (`-- --aab`) and their review | Undecided |

**Android is beginning to require verified developers, outside Google Play too.** It
[started on 2026-09-30](https://developer.android.com/developer-verification) for certified phones in Brazil, Indonesia,
Singapore and Thailand, and is to reach other countries from 2027. The page mentions a limited account for
hobbyists, for up to 50 devices, and a way for experienced users to install unverified apps anyway. Which of them
suits this project is decided before A5. It may mean that somebody registers under their legal name, and that is a
choice for that person and not a build step.

Whatever the channel, GPL-3.0 applies: each release says which commit it was built from.

## Continuous integration

CI runs on Windows today (`.github/workflows/ci.yml`), and those jobs stay as they are. A0 adds one that builds an
unsigned debug APK for `aarch64`, so that a change made for Windows cannot break Android unseen. A release is
signed by a person at first. If that moves to CI, the key goes in as an encrypted secret and never into a pull
request's build.
