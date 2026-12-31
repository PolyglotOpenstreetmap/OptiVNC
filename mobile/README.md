# OptiVNC mobile

The app opens on **VNC**; **SFTP** is the other tab.

## VNC

Enter the host, port and password of a VNC server and tap **Connect**. A
Raspberry Pi with RealVNC Server also needs a username: use the name and
password of your account on the Pi.
Servers you have connected to are listed below the form. The password is
kept in secure storage if you enable **Remember password**.

**Require encryption** is on by default and refuses servers that cannot
encrypt the session. With it off, OptiVNC still uses encryption where the
server offers it. Turn it off for one server only if you trust the network in
between.

| Security type | Session | Used by |
|---------------|---------|---------|
| None (1), VNC password (2), Tight (16) | not encrypted | most servers, TightVNC |
| VeNCrypt (19): TLS and X509, each with None, Vnc or Plain | encrypted | TigerVNC, wayvnc, QEMU |
| RSA-AES (5, 129), two-step (13, 133) | encrypted | RealVNC, TigerVNC, wayvnc |
| RSA-AES for the login only (6, 130) | not encrypted | RealVNC, TigerVNC |
| Apple (30) | not encrypted | macOS Screen Sharing, wayvnc |

TLS without a certificate, TigerVNC's default, keeps others from listening
in but cannot tell you that the server is the right one.

The key or certificate a server presents on the first connection is remembered; if it
changes, the app shows both fingerprints and asks before it connects.

| Gesture | Effect |
|---------|--------|
| Tap, double tap | Click, double click |
| Long press | Right click |
| Drag with one finger | Drag with the left button |
| Pinch | Zoom |
| Drag with two fingers | Scroll; when zoomed in, move the view |

The bar at the bottom opens the keyboard, switches one finger to scrolling
and has the keys a phone keyboard lacks. Ctrl, Alt, Shift and Win apply to
the next key.

**View only**, the open lock in that bar or the switch in the form, stops
everything OptiVNC sends to the remote desktop: touches, scrolling, keys and the
clipboard. You can still zoom, and move the view with one finger. Hold
**Hold to unlock** to send input again; a tap is not enough. The app remembers
the choice for each server.

When you return to the app, **Updating the picture…** shows until a whole
new picture has arrived. Touches and keys are not sent before that, as they would
act on something you cannot see yet.

On Android the app opens `vnc://host[:port]` links. It connects at once to
a saved server; for any other it fills in the form and waits. A password in
a link is ignored.

## SFTP

The folder button next to a saved VNC server, or **Files on this server** in
the menu of an open session, starts here with that server filled in; the
desktop stays connected. After a VNC connection the SFTP tab is filled in for
that server too, unless you typed another address there; it also offers your
saved VNC servers. If the VNC login has a username, its saved password is
filled in too.

Connect to an SFTP server with its hostname, port, username, and password or
SSH key.
On first use, compare the fingerprint with a trusted source before
approving it. If the fingerprint changes, verify the change with the
server administrator before using **Forget fingerprint** to start a new
verification.

The **Local** pane contains the app's files. **Import** copies files chosen
from the system picker, and **Share** passes a local file to the system
share sheet. Select a local file to upload it or a remote file to download
it. You can open folders, create folders, and delete files and empty
folders in both panes. Transfer status shows when a file is in progress
and how many bytes were transferred on completion.

The app remembers the last endpoint. It stores the verified fingerprint
in secure storage and saves the password there if you enable **Remember
password**.

### SSH keys

**Create key** makes an Ed25519 key on the phone; **Import key** takes an
OpenSSH or PEM private key, pasted or from a file, and asks for its passphrase
if it has one. The app
keeps one key, without its passphrase, in Android's encrypted storage.

To log in to a server without a password, connect with the password once and
tap the key button at the top. OptiVNC adds the public key to
`.ssh/authorized_keys` over SFTP, so it also works for accounts without a
command line. It keeps the keys already there, and then tries the new key. If
the server does not accept it, ask its administrator: the server may read keys
from another place or not allow them. You can also send the public key with
**Share public key**.

If a key exists, it is offered to every SFTP server you connect to while
**Log in with SSH key** is on. SSH certificates are not supported.

## If the phone cannot read what it saved

OptiVNC then shows an error and does not connect or start over by itself: a lost
server identity would make it accept any server. Try again first. If it keeps
failing, replace only what is unreadable: type a password again, tap **Forget
identity** under the error of a VNC server, use **Forget fingerprint** for an
SFTP server, or import an SSH key again. After **Forget identity** the next
connection trusts whatever identity the server presents, so do it only on a
network you trust; saved servers and passwords are kept.
Clearing the app's data in the phone's settings deletes everything it saved.

## Building for Android

Install Flutter 3.50 or newer, the Android SDK and NDK, and
[cargo-ndk](https://github.com/bbqsrc/cargo-ndk). The Gradle runner uses
the Flutter defaults for the Android SDK and NDK. From the repository
root, build the Rust library for the Android ABIs you want to package:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
nice cargo ndk -t arm64-v8a -t x86_64 -o mobile/android/app/src/main/jniLibs build --release -p optivnc_ffi
cd mobile
flutter pub get
flutter build apk --debug --target-platform android-arm64,android-x64
```

For an ARM64 phone only, use `-t arm64-v8a` and
`--target-platform android-arm64`. The app opens the packaged
`liboptivnc_ffi.so`. Use your own app ID for distribution.

Release builds are unsigned unless `mobile/android/key.properties` (ignored by
git) sets `storeFile` (relative to `mobile/android`), `storePassword`,
`keyAlias` and `keyPassword` for your own keystore.

## Building for iOS

On macOS with Xcode and Flutter 3.50 or newer, build the Rust static archive
from the repository root and copy it to the path used by the Xcode runner:

```sh
rustup target add aarch64-apple-ios
# The iOS version of the Xcode project; OpenSSL does not link for Rust's older default.
export IPHONEOS_DEPLOYMENT_TARGET=15.0
nice cargo build --release -p optivnc_ffi --target aarch64-apple-ios
mkdir -p mobile/ios/RustLibraries/device
cp target/aarch64-apple-ios/release/liboptivnc_ffi.a mobile/ios/RustLibraries/device/
cd mobile
flutter pub get
flutter build ios --no-codesign
```

For an Apple Silicon simulator, build for `aarch64-apple-ios-sim` and put
the archive in `mobile/ios/RustLibraries/simulator` before running
`flutter build ios --simulator`. For an Intel simulator use
`x86_64-apple-ios`. The runner links the corresponding archive into the
app and exposes the bridge symbols. Configure an Apple team and bundle
identifier in Xcode before installing on a device.
