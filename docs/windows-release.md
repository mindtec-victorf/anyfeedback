# Windows release: antivirus

The setup ships without a Windows code-signing certificate, so Windows may warn of an unknown publisher. Norton and Defender may also block a new version only because few people have run it.

After each release:

1. Download the Windows files from the release: anyfeedback-x86_64-pc-windows-msvc.exe and the setup .exe.
2. Submit each one as a false positive:
   - Microsoft Defender: https://www.microsoft.com/en-us/wdsi/filesubmission (choose "Software developer").
   - Norton: https://submit.norton.com/ (choose "False positive").
3. Note each submission number in the release notes.

Every `.exe` carries company IF Soluções, the product name and the crate version in its file properties, written by `build.rs`. The installers name IF Soluções as publisher.

The setup also installs the CLI: it ships `anyfeedback.exe` as a sidecar and copies it to `~/.anyfeedback/bin`, so building the app locally on Windows needs the CLI at `app/binaries/anyfeedback-x86_64-pc-windows-msvc.exe`.

## Release signature

The release workflow signs `SHA256SUMS` into `SHA256SUMS.sig` with an ECDSA P-256 key. The app runs a downloaded setup, and `install.sh` installs a binary, only when that signature matches `app/updater.pub`, the single place of the public key. A tag publishes nothing without the public key and the secret. This is not a Windows certificate and does not change what SmartScreen shows.

Create the key once, in Git Bash, outside any repository. The second command asks for a new password:

```sh
mkdir -p ~/anyfeedback-key && cd ~/anyfeedback-key
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -aes-256-cbc -out signing.key
openssl pkey -in signing.key -pubout -out updater.pub
```

1. Keep a copy of `signing.key` and of its password in two places that are not this computer: a password manager and a disconnected drive.
2. On GitHub, open Settings, Environments, New environment, name `release`. Under "Deployment branches and tags" allow only the tag rule `v*`. Add yourself as required reviewer, so each release waits for your approval.
3. In that environment add the secrets `SIGNING_KEY` (the whole `signing.key` file) and `SIGNING_PASSWORD`.
4. Replace the line of `app/updater.pub` with the whole `updater.pub` file, commit, and publish a release right away: from that commit on, `install.sh` refuses releases without a signature.

Apps up to 2.11.1 check only `SHA256SUMS`, so they update to the first signed release with no extra step, without verifying a signature. From that release on, they require one.

- **Key or password lost:** installed apps refuse every later release. Make a new pair, and each person downloads the next setup from the release page and opens it once.
- **Changing the key:** publish one release that carries the new public key in `app/updater.pub` and is signed with the old key in the secret, then change the secret. Apps that skip that release need the manual download.
- **Key stolen:** change it the same way. Whoever holds the old key can still sign for apps that did not update.
