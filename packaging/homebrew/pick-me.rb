class PickMe < Formula
  desc "Menubar color picker that picks colors from anywhere on screen"
  homepage "https://github.com/mseptirymen/pick-me"
  url "https://github.com/mseptirymen/pick-me/archive/refs/tags/v0.1.0.tar.gz"
  sha256 "09dcb1a55176361d810dfbbd6ee66429b58e476dfef3a058bf44039bdbb634f9"
  license "MIT"

  livecheck do
    url :stable
    strategy :github_latest
  end

  depends_on "git" => :build
  depends_on "pkgconf" => :build
  depends_on "rust" => :build

  on_linux do
    depends_on "fontconfig"
    depends_on "freetype"
    depends_on "libxkbcommon"
    depends_on "vulkan-loader"
    depends_on "wayland"
    depends_on "wayland-protocols"
  end

  def install
    system "cargo", "build", "--release", "--locked"
    bin.install "target/release/pick-me"
    (share/"applications").install "packaging/dev.mich.pick-me.desktop"
    (share/"icons/hicolor/scalable/apps").install "assets/pick-me.svg"
  end

  def caveats
    linux = <<~EOS
      Screen capture needs a tool for your compositor: grim (wlroots and Hyprland) or
      spectacle (KDE) from your distribution, or ImageMagick's import on X11
      (brew install imagemagick).

      The desktop entry is installed now. Log out and back in, or restart the portal,
      so it is picked up and Ctrl+Alt+C is registered.

      Nothing starts at login. Start pick-me once, or bind it yourself, for example in
      Hyprland:

        hl.bind("CTRL + ALT + C", hl.dsp.exec_cmd("pick-me --toggle"))
    EOS
    macos = <<~EOS
      Screen capture needs Screen Recording permission, granted on first use.

      That permission is tied to the binary's path, so brew upgrade may ask again.

      Nothing starts at login. Add pick-me to Login Items to start it at login.
    EOS
    on_macos { puts macos }
    on_linux { puts linux }
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/pick-me --version")
  end
end
