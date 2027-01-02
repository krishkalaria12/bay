// What /downloads/ offers. The Mac download is the latest GitHub release's (public/_redirects); Linux releases are never
// "latest" (scripts/linux/publish.sh), so their files are linked by version: bump `linuxVersion` with each linux-v tag.
import { site } from "./site";

export const linuxVersion = "1.3.0";

const linuxFile = (name: string) => `${site.github}/releases/download/linux-v${linuxVersion}/${name}`;

/** One command per line; a line starting with # is a comment, shown but never copied. */
export type Commands = readonly string[];

/** A terminal install for Apple silicon Macs: the same DMG as the button, copied into /Applications. */
export const macCommands: Commands = [
  "# Download Bay, copy it into Applications and open it",
  "dmg=$(mktemp) &&",
  `curl -fsSL -o "$dmg" ${site.url}${site.downloadUrl} &&`,
  "mnt=$(mktemp -d) &&",
  'hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mnt" "$dmg" &&',
  'ditto "$mnt/Bay.app" /Applications/Bay.app &&',
  'hdiutil detach -quiet "$mnt" && rm -f "$dmg" &&',
  "open -a Bay",
];

/** The signed repositories and the AUR, as docs/linux-install.md has them. `match` is tested against the user agent. */
export const distros = [
  {
    id: "debian",
    name: "Ubuntu & Debian",
    also: "Linux Mint, Pop!_OS, elementary OS",
    match: "ubuntu|debian|mint|pop",
    commands: [
      "# Add Bay's signed repository, then install",
      `curl -fsSL ${site.url}/linux/bay.gpg | sudo tee /usr/share/keyrings/bay.gpg >/dev/null`,
      `echo "deb [arch=amd64 signed-by=/usr/share/keyrings/bay.gpg] ${site.url}/linux/apt ./" | sudo tee /etc/apt/sources.list.d/bay.list`,
      "sudo apt update && sudo apt install bay-browser",
    ],
  },
  {
    id: "fedora",
    name: "Fedora",
    also: "RHEL, CentOS Stream, Nobara",
    match: "fedora|rhel|centos|red hat",
    commands: [
      "# Add Bay's signed repository, then install",
      `sudo curl -fsSL -o /etc/yum.repos.d/bay.repo ${site.url}/linux/bay.repo`,
      "sudo dnf install bay-browser",
    ],
  },
  {
    id: "opensuse",
    name: "openSUSE",
    also: "Tumbleweed and Leap",
    match: "suse",
    commands: ["# Add Bay's signed repository, then install", `sudo zypper addrepo ${site.url}/linux/bay.repo`, "sudo zypper install bay-browser"],
  },
  {
    id: "arch",
    name: "Arch (AUR)",
    also: "Manjaro, EndeavourOS, CachyOS",
    match: "arch|manjaro|endeavour|cachy",
    commands: [
      "# bay-browser-bin in the AUR, with your helper",
      "yay -S bay-browser-bin",
      "# or: paru -S bay-browser-bin",
      "# or by hand:",
      "# git clone https://aur.archlinux.org/bay-browser-bin.git && cd bay-browser-bin && makepkg -si",
    ],
  },
] as const;

export const linuxPackages = [
  {
    name: "AppImage",
    file: `Bay-${linuxVersion}-x86_64.AppImage`,
    body: "Any distribution. Make it executable and run it; it updates through zsync.",
    featured: true,
  },
  {
    name: ".deb",
    file: `bay-browser_${linuxVersion}_amd64.deb`,
    body: "Ubuntu, Debian and their family, installed by hand.",
  },
  {
    name: ".rpm",
    file: `bay-browser-${linuxVersion}-1.x86_64.rpm`,
    body: "Fedora, openSUSE and RHEL, installed by hand.",
  },
  {
    name: "Tarball",
    file: `bay-${linuxVersion}-linux-x64.tar.xz`,
    body: "The /opt/bay tree the packages install. Run opt/bay/bay-wrapper.",
  },
  {
    name: "NixOS",
    file: `bay-${linuxVersion}-nixos-x64.nar.zst`,
    body: "Bay and its whole closure, for nix-store --import. Its README has the steps.",
    readme: linuxFile(`bay-${linuxVersion}-nixos-x64.README`),
  },
].map((p) => ({ ...p, url: linuxFile(p.file) }));

export const linuxVerify = {
  sums: linuxFile(`bay-${linuxVersion}-linux-SHA256SUMS`),
  signature: linuxFile(`bay-${linuxVersion}-linux-SHA256SUMS.asc`),
  key: `${site.url}/linux/bay.asc`,
  commands: [
    "gpg --import bay.asc",
    `gpg --verify bay-${linuxVersion}-linux-SHA256SUMS.asc`,
    `sha256sum --ignore-missing -c bay-${linuxVersion}-linux-SHA256SUMS`,
  ],
};
