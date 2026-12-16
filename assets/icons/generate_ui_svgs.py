#!/usr/bin/env python3
"""Generate canonical 24x24 Lucide-style UI SVG icons and sync to desktop-rust/assets/icons/ui."""
import os
import shutil

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
OUT_DIR = os.path.join(SCRIPT_DIR, "ui")
RUST_UI_DIR = os.path.abspath(os.path.join(SCRIPT_DIR, "..", "..", "desktop-rust", "assets", "icons", "ui"))
SWIFT_UI_DIR = os.path.abspath(os.path.join(SCRIPT_DIR, "..", "..", "desktop-macos-swift", "assets", "icons", "ui"))

ICONS = {
    "zap": '<path d="M13 2 3 14h9l-1 8 10-12h-9z"/>',
    "usb": '<circle cx="10" cy="7" r="2"/><circle cx="18" cy="11" r="2"/><circle cx="4" cy="18" r="2"/><path d="M10 9v3.5a2 2 0 0 0 2 2h4a2 2 0 0 0 2-2V13"/><path d="M6 18h6a2 2 0 0 0 2-2V5"/>',
    "wifi": '<path d="M12 20h.01"/><path d="M8.5 16.429a5 5 0 0 1 7 0"/><path d="M5 12.859a10 10 0 0 1 14 0"/><path d="M2 8.82a15 15 0 0 1 20 0"/>',
    "film": '<rect x="2" y="3" width="20" height="18" rx="2"/><path d="M7 3v18"/><path d="M17 3v18"/><path d="M2 12h20"/><path d="M2 7.5h5"/><path d="M2 16.5h5"/><path d="M17 7.5h5"/><path d="M17 16.5h5"/>',
    "radio": '<circle cx="12" cy="12" r="2"/><path d="M16.24 7.76a6 6 0 0 1 0 8.48"/><path d="M7.76 16.24a6 6 0 0 1 0-8.48"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/><path d="M4.93 19.07a10 10 0 0 1 0-14.14"/>',
    "rocket": '<path d="M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09z"/><path d="M12 15l-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2z"/><path d="M9 12H4s.55-3.03 2-4c1.62-1.08 5 0 5 0"/><path d="M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5"/>',
    "crosshair": '<circle cx="12" cy="12" r="9"/><path d="M22 12h-4"/><path d="M6 12H2"/><path d="M12 6V2"/><path d="M12 22v-4"/>',
    "qr-code": '<rect x="3" y="3" width="6" height="6" rx="1"/><rect x="15" y="3" width="6" height="6" rx="1"/><rect x="3" y="15" width="6" height="6" rx="1"/><path d="M15 15h2v2h-2z"/><path d="M19 15h2v2"/><path d="M15 19v2h2"/><path d="M19 19h2v2h-2z"/><path d="M12 3v3"/><path d="M3 12h3"/>',
    "globe": '<circle cx="12" cy="12" r="9.5"/><path d="M2.5 12h19"/><path d="M12 2.5a14.5 14.5 0 0 1 0 19"/><path d="M12 2.5a14.5 14.5 0 0 0 0 19"/>',
    "signal": '<path d="M4 20v-4"/><path d="M9 20v-8"/><path d="M14 20v-12"/><path d="M19 20V4"/>',
    "smartphone": '<rect x="6" y="2" width="12" height="20" rx="2.5"/><path d="M11 18h2"/>',
    "laptop": '<path d="M4 6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v9H4z"/><path d="M2 18h20"/>',
    "home": '<path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"/>',
    "keyboard": '<rect x="2" y="5" width="20" height="14" rx="2"/><path d="M6 9h.01"/><path d="M10 9h.01"/><path d="M14 9h.01"/><path d="M18 9h.01"/><path d="M6 12.5h.01"/><path d="M10 12.5h.01"/><path d="M14 12.5h.01"/><path d="M18 12.5h.01"/><path d="M7 16h10"/>',
    "camera": '<path d="M4 7h3l2-2.5h6L17 7h3a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2z"/><circle cx="12" cy="13.5" r="3.5"/>',
    "power": '<path d="M12 3v8"/><path d="M18.36 6.64a9 9 0 1 1-12.73 0"/>',
    "rotate-cw": '<path d="M21 4v5h-5"/><path d="M20.49 15A9 9 0 1 1 21 9l-2.3-2.3"/>',
    "refresh-cw": '<path d="M21 4v5h-5"/><path d="M3 12a9 9 0 0 1 15-6.7L21 9"/><path d="M3 20v-5h5"/><path d="M21 12a9 9 0 0 1-15 6.7L3 15"/>',
    "compass": '<circle cx="12" cy="12" r="9.5"/><path d="M15.6 8.4l-2.1 5.1-5.1 2.1 2.1-5.1z"/>',
    "sliders": '<path d="M4 21v-7"/><path d="M4 10V3"/><path d="M12 21v-9"/><path d="M12 8V3"/><path d="M20 21v-5"/><path d="M20 12V3"/><path d="M1 14h6"/><path d="M9 8h6"/><path d="M17 16h6"/>',
    "settings": '<circle cx="12" cy="12" r="3"/><path d="M12 2.5v2.2"/><path d="M12 19.3v2.2"/><path d="M4.9 4.9l1.6 1.6"/><path d="M17.5 17.5l1.6 1.6"/><path d="M2.5 12h2.2"/><path d="M19.3 12h2.2"/><path d="M4.9 19.1l1.6-1.6"/><path d="M17.5 6.5l1.6-1.6"/><circle cx="12" cy="12" r="7.2"/>',
    "wrench": '<path d="M14.7 6.3a4.5 4.5 0 0 0-6.2 6.2l-5.3 5.3a1.5 1.5 0 0 0 2.1 2.1l5.3-5.3a4.5 4.5 0 0 0 6.2-6.2l-2.4 2.4-2.1-.6-.6-2.1z"/>',
    "volume-2": '<path d="M11 5 6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M18.5 5.5a9 9 0 0 1 0 13"/>',
    "volume-1": '<path d="M11 5 6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/>',
    "volume-x": '<path d="M11 5 6 9H3v6h3l5 4z"/><path d="M21 9l-5 6"/><path d="M16 9l5 6"/>',
    "mic": '<rect x="9" y="2.5" width="6" height="11" rx="3"/><path d="M5 10.5a7 7 0 0 0 14 0"/><path d="M12 17.5v4"/><path d="M8.5 21.5h7"/>',
    "headphones": '<path d="M4 15v-3a8 8 0 0 1 16 0v3"/><rect x="3" y="14" width="4" height="6" rx="1.5"/><rect x="17" y="14" width="4" height="6" rx="1.5"/>',
    "phone": '<path d="M6.5 3h3l1.5 4.5-2 1.5a12 12 0 0 0 6 6l1.5-2L21 14.5v3a2 2 0 0 1-2.2 2A16.5 16.5 0 0 1 4.5 5.2 2 2 0 0 1 6.5 3z"/>',
    "music": '<path d="M9 17.5V5l10-2v12.5"/><circle cx="6.5" cy="17.5" r="2.5"/><circle cx="16.5" cy="15.5" r="2.5"/>',
    "vibrate": '<rect x="8" y="4" width="8" height="16" rx="2"/><path d="M4.5 8v8"/><path d="M2 10v4"/><path d="M19.5 8v8"/><path d="M22 10v4"/>',
    "activity": '<path d="M2 12h4l2.8-6.5L13 18l3-6h6"/>',
    "bell": '<path d="M6 8.5a6 6 0 0 1 12 0c0 5.5 2 7 2 7H4s2-1.5 2-7"/><path d="M10.2 19a2 2 0 0 0 3.6 0"/>',
    "bell-off": '<path d="M8.5 4.2A6 6 0 0 1 18 8.5c0 2.6.4 4.3.9 5.3"/><path d="M6 8.5c0 5.5-2 7-2 7h11.5"/><path d="M10.2 19a2 2 0 0 0 3.6 0"/><path d="M3 3l18 18"/>',
    "clipboard": '<rect x="8" y="2.5" width="8" height="4" rx="1"/><path d="M8 4.5H6a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-13a2 2 0 0 0-2-2h-2"/>',
    "image": '<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8.5" cy="9.5" r="1.5"/><path d="M21 15l-4.8-4.8a1.5 1.5 0 0 0-2.1 0L6 18.5"/>',
    "folder": '<path d="M3 6.5A2 2 0 0 1 5 4.5h4.2l2 2.5H19a2 2 0 0 1 2 2v8.5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
    "folder-open": '<path d="M3 18.5V6.5a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2V11"/><path d="M3.5 19.5 6 11h15.5l-2.5 8.5z"/>',
    "file": '<path d="M14 3H6.5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V8.5z"/><path d="M14 3v5.5h5.5"/>',
    "upload": '<path d="M12 15V4"/><path d="M7.5 8.5 12 4l4.5 4.5"/><path d="M4 16v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3"/>',
    "download": '<path d="M12 4v11"/><path d="M7.5 10.5 12 15l4.5-4.5"/><path d="M4 16v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3"/>',
    "link": '<path d="M10 13.5a4.5 4.5 0 0 0 6.4.4l2.8-2.8a4.5 4.5 0 0 0-6.4-6.4L11.2 6.3"/><path d="M14 10.5a4.5 4.5 0 0 0-6.4-.4l-2.8 2.8a4.5 4.5 0 0 0 6.4 6.4l1.6-1.6"/>',
    "package": '<path d="M12 2.5 20 7v10l-8 4.5L4 17V7z"/><path d="M12 11.5 20 7"/><path d="M12 11.5 4 7"/><path d="M12 11.5v10"/>',
    "message-square": '<path d="M4 5.5A2 2 0 0 1 6 3.5h12a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H8.5L4 21z"/>',
    "map-pin": '<path d="M12 21s6.5-5.6 6.5-11a6.5 6.5 0 1 0-13 0c0 5.4 6.5 11 6.5 11z"/><circle cx="12" cy="10" r="2.2"/>',
    "battery": '<rect x="2" y="7" width="17" height="10" rx="2"/><path d="M21 10v4"/>',
    "battery-charging": '<path d="M6 7H4a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2h2"/><path d="M16 7h1a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-1"/><path d="M21 10v4"/><path d="M11.5 6.5 8.5 12h4l-2 5.5"/>',
    "key": '<circle cx="7.5" cy="15.5" r="4"/><path d="M10.4 12.6 19 4"/><path d="M16.5 6.5l2.5 2.5"/><path d="M14 9l2.5 2.5"/>',
    "lock": '<rect x="4" y="10.5" width="16" height="10" rx="2"/><path d="M7.5 10.5V7a4.5 4.5 0 0 1 9 0v3.5"/>',
    "shield": '<path d="M12 2.5 4.5 5.5v6c0 5 3.3 8.8 7.5 10 4.2-1.2 7.5-5 7.5-10v-6z"/><path d="M9.2 12.2l2 2 3.8-4"/>',
    "check": '<path d="M4.5 12.5 9.5 17.5 19.5 6.5"/>',
    "x": '<path d="M6 6l12 12"/><path d="M18 6l-12 12"/>',
    "plus": '<path d="M12 5v14"/><path d="M5 12h14"/>',
    "trash-2": '<path d="M4 6h16"/><path d="M9 6V3.5h6V6"/><path d="M6.5 6l1 14a1.5 1.5 0 0 0 1.5 1.5h6a1.5 1.5 0 0 0 1.5-1.5l1-14"/><path d="M10 10.5v6"/><path d="M14 10.5v6"/>',
    "alert-triangle": '<path d="M10.3 3.8 2.4 17.5A2 2 0 0 0 4.1 20.5h15.8a2 2 0 0 0 1.7-3L13.7 3.8a2 2 0 0 0-3.4 0z"/><path d="M12 9v4.5"/><path d="M12 17h.01"/>',
    "book-open": '<path d="M2 5.5A2.5 2.5 0 0 1 4.5 3H10a2 2 0 0 1 2 2v14.5a1.5 1.5 0 0 0-1.5-1.5H2z"/><path d="M22 5.5A2.5 2.5 0 0 0 19.5 3H14a2 2 0 0 0-2 2v14.5a1.5 1.5 0 0 1 1.5-1.5H22z"/>',
    "log-out": '<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><path d="M16 17l5-5-5-5"/><path d="M21 12H9"/>',
    "corner-down-left": '<path d="M9 10 4 15l5 5"/><path d="M20 5v6a4 4 0 0 1-4 4H4"/>',
    "square": '<rect x="5.5" y="5.5" width="13" height="13" rx="2"/>',
    "circle-dot": '<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="3"/>',
    "sun": '<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="M4.93 4.93L6.34 6.34"/><path d="M17.66 17.66L19.07 19.07"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="M6.34 17.66L4.93 19.07"/><path d="M19.07 4.93L17.66 6.34"/>',
    "moon": '<path d="M21 12.79A9 9 0 1 1 11.21 3a7 7 0 0 0 9.79 9.79z"/>',
    "rotate-ccw": '<path d="M3 4v5h5"/><path d="M3.51 15a9 9 0 1 0 2.13-9.36L3 8"/>',
    "arrow-up": '<path d="M12 19V5"/><path d="M5 12l7-7 7 7"/>',
    "arrow-left": '<path d="M19 12H5"/><path d="M12 19l-7-7 7-7"/>',
    "chevron-down": '<path d="M6 9l6 6 6-6"/>',
    "chevron-right": '<path d="M9 18l6-6-6-6"/>',
    "play": '<path d="M7 5l12 7-12 7z"/>',
    "info": '<circle cx="12" cy="12" r="9.5"/><path d="M12 16v-4"/><path d="M12 8h.01"/>',
}

def main():
    os.makedirs(OUT_DIR, exist_ok=True)
    for name, body in sorted(ICONS.items()):
        svg = (
            '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" '
            'fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round">\n'
            f'  {body}\n'
            '</svg>\n'
        )
        with open(os.path.join(OUT_DIR, f"{name}.svg"), "w", encoding="utf-8") as f:
            f.write(svg)

    for dest in (RUST_UI_DIR, SWIFT_UI_DIR):
        os.makedirs(dest, exist_ok=True)
        for fn in os.listdir(OUT_DIR):
            if fn.endswith(".svg"):
                shutil.copy2(os.path.join(OUT_DIR, fn), os.path.join(dest, fn))
    print(f"Generated {len(ICONS)} SVG UI icons in {OUT_DIR} (+ synced to desktop-rust & desktop-macos-swift)")

if __name__ == "__main__":
    main()
