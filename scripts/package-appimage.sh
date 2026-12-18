#!/bin/sh
# Builds an AppImage:  package-appimage.sh <x86_64|aarch64> <oskit-binary> <version> <output-dir>
# One file that runs on most Linux systems without installing.
set -e
arch=$1 bin=$2 version=$3 out=$4
here="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"; app="$work/OSKit.AppDir"
mkdir -p "$app/usr/bin" "$out"
install -m 755 "$bin" "$app/usr/bin/oskit"
cp -R "$here/base" "$app/usr/bin/base"
cp "$here/README.md" "$app/usr/bin/"
cp "$here/packaging/linux/oskit.png" "$app/oskit.png"
printf '[Desktop Entry]\nType=Application\nName=OSKit\nComment=Build your own operating system\nExec=oskit\nIcon=oskit\nTerminal=false\nCategories=Utility;System;\n' > "$app/oskit.desktop"
printf '#!/bin/sh\nHERE="$(dirname "$(readlink -f "$0")")"\nexec "$HERE/usr/bin/oskit" "$@"\n' > "$app/AppRun"
chmod 755 "$app/AppRun"
tool="${APPIMAGETOOL:-$work/appimagetool}"
if [ ! -x "$tool" ]; then
    curl -fsSL -o "$tool" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$arch.AppImage"
    chmod +x "$tool"
fi
# --appimage-extract-and-run: build servers often have no FUSE.
ARCH=$arch "$tool" --appimage-extract-and-run -n "$app" "$out/OSKit-$version-linux-$arch.AppImage" >/dev/null
rm -rf "$work"
