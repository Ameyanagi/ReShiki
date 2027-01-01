# Homebrew installation on macOS

The [stable tap](https://github.com/Ameyanagi/homebrew-tap) installs the app in
Applications and links the `reshiki` command. Homebrew selects the Apple Silicon
or Intel disk image from the same release as the manual download.

The install guide used to go straight from the download links to the first
drawing. Both screenshots show the same part of the guide in Chromium at 100%.

![The processor guide and download links lead directly to Start drawing](../images/pr-reviews/homebrew/before.png)

![The new Homebrew section shows the install command, trust instructions, version check and uninstall command](../images/pr-reviews/homebrew/after.png)

With Homebrew 7.0.22 on Apple Silicon, the public tap installed version 0.18.0
in an isolated Applications folder. The signature check passed and
`reshiki --cli info` reported 0.18.0. Uninstall removed the app and command.
Both disk images passed the strict online audit. The Intel app was not run.
