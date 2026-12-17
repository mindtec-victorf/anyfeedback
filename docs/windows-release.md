# Windows release: antivirus

The Windows files are not signed yet. Until signing joins the release workflow, Norton and Defender may block a new version only because few people have run it.

After each release:

1. Download the Windows files from the release: anyfeedback-x86_64-pc-windows-msvc.exe and the setup .exe.
2. Submit each one as a false positive:
   - Microsoft Defender: https://www.microsoft.com/en-us/wdsi/filesubmission (choose "Software developer").
   - Norton: https://submit.norton.com/ (choose "False positive").
3. Note each submission number in the release notes.

Every `.exe` carries company IF Soluções, the product name and the crate version in its file properties, written by `build.rs`. The installers name IF Soluções as publisher.

The setup also installs the CLI: it ships `anyfeedback.exe` as a sidecar and copies it to `~/.anyfeedback/bin`, so building the app locally on Windows needs the CLI at `app/binaries/anyfeedback-x86_64-pc-windows-msvc.exe`.
