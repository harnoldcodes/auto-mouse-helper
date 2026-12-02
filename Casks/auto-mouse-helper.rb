cask "auto-mouse-helper" do
  version "1.0.0"
  sha256 "e44bf06d01dde08af8cdc4119f53caa6d4bef3b44d2c78185bf6fb4e09e8bfb2"

  url "https://github.com/harnoldcodes/auto-mouse-helper/releases/download/v#{version}/Auto-Mouse-Helper-#{version}.zip"
  name "Auto-Mouse Helper"
  desc "Auto-Mouse Layer and Drag Scroll for a Dygma Defy or ZSA Voyager, with any trackball"
  homepage "https://github.com/harnoldcodes/auto-mouse-helper"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: :ventura

  app "Auto-Mouse Helper.app"

  # The app is signed with the project's own certificate, not an Apple Developer ID, so
  # macOS would refuse to open a downloaded copy. (Install steps run in a sandbox that
  # can't open apps, so the caveat below asks you to.)
  postflight_steps do
    run "/usr/bin/xattr",
        args:         ["-dr", "com.apple.quarantine", "{{appdir}}/Auto-Mouse Helper.app"],
        must_succeed: false
  end

  uninstall launchctl: "io.github.harnoldcodes.auto-mouse-helper.login",
            quit:      "io.github.harnoldcodes.auto-mouse-helper"

  zap trash: [
    "~/.config/auto-mouse-helper",
    "~/.local/state/auto-mouse-helper/backup",
    "~/Library/Logs/auto-mouse-helper.log",
    "~/Library/Logs/auto-mouse-helper.old.log",
  ]

  caveats <<~EOS
    Open Auto-Mouse Helper from Applications to start it the first time. It lives in the
    menu bar and starts at login from then on; `brew upgrade` reopens it after updating.
  EOS
end
