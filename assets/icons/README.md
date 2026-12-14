# OptiVNC · Amber cursor

The editable SVG in Source was traced from the selected chat preview. Highlights and gradients are approximate. All sizes were rendered from this vector design. The Symbol files omit the navy background.

## Desktop
- Windows — Set Windows/OptiVNC.ico as the executable icon. It contains ten PNG images from 16 to 256 px for modern Windows.
- macOS — Copy AppIcon.appiconset into Assets.xcassets or use OptiVNC.icns for a standalone bundle. The iconset includes standard and Retina images with transparent margins.
- Linux — Install the hicolor tree under ~/.local/share/icons/ and use Icon=optivnc in the desktop entry.

## Mobile
- iOS and iPadOS — Import iOS/AppIcon.appiconset into Assets.xcassets. The 1024 px marketing image and device icons are opaque.
- Android — Merge Android/res into app/src/main/res and set android:icon="@mipmap/ic_launcher". Use the same resource for android:roundIcon if present. Compile with SDK 33 or later for themed icons. Adaptive icons use a solid navy background and extra space for launcher masks. PlayStore.png is the separate store listing image.

## Web
Copy Web to your site root. Adjust start_url and paths for a subdirectory deployment.

    <link rel="icon" href="/favicon.ico" sizes="any">
    <link rel="icon" href="/favicon.svg" type="image/svg+xml">
    <link rel="apple-touch-icon" href="/apple-touch-icon.png">
    <link rel="manifest" href="/site.webmanifest">

PNG contains square artwork. Transparent contains the standalone ring and arrow. Both go up to 2048 px.

## In this repository

This folder holds the pack as delivered, without the 1024 and 2048 px PNGs,
the PDF and the macOS icon sets (the `.icns` holds the same images). The
Android and iOS icons are in place under `mobile/`. The desktop program
embeds `Windows/OptiVNC.ico` as its program icon (see `build.rs`) and uses
`PNG/OptiVNC-256.png` as its window icon.
