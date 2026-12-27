cask "miao-desktop" do
  arch arm: "arm64", intel: "x64"

  version "0.5.51"
  sha256 arm:   "6f264a8b832329add7c0c564ad1c0b60771e8101267dc2c2d8e1eab6489543ce",
         intel: "744ebd57c9f302fd3a9f4af31579e06a54c2a6514b445f5d115eb5bc889d1eb6"

  url "https://github.com/mttydev/miao/releases/download/v#{version}/miao-desktop-macos-#{arch}.dmg"
  name "MiaoDesktop"
  desc "Native Rust-powered AI coding desktop studio with prompt-cache savings and Git workflow"
  homepage "https://mtty.dev/miao"

  livecheck do
    url :url
    strategy :github_latest
  end

  app "miao.app"

  zap trash: [
    "~/Library/Application Support/com.mttydev.miao.desktop",
    "~/Library/Caches/com.mttydev.miao.desktop",
    "~/Library/Preferences/com.mttydev.miao.desktop.plist",
    "~/Library/Saved Application State/com.mttydev.miao.desktop.savedState",
  ]
end
