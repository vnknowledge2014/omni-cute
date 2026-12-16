#!/usr/bin/env python3
"""Convert canonical 24x24 UI SVG icons to Android VectorDrawable XML files."""
import os
import xml.etree.ElementTree as ET

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
UI_DIR = os.path.join(SCRIPT_DIR, "ui")
CTRL_DRAWABLE = os.path.abspath(os.path.join(SCRIPT_DIR, "..", "..", "android-controller", "res", "drawable"))
AGENT_DRAWABLE = os.path.abspath(os.path.join(SCRIPT_DIR, "..", "..", "android-auto-wireless-adb", "res", "drawable"))


def circle_to_path(cx: float, cy: float, r: float) -> str:
    return (
        f"M{cx - r:g},{cy:g}"
        f"a{r:g},{r:g} 0 1,0 {2 * r:g},0"
        f"a{r:g},{r:g} 0 1,0 -{2 * r:g},0z"
    )


def rect_to_path(x: float, y: float, w: float, h: float, rx: float) -> str:
    rx = min(rx, w / 2.0, h / 2.0)
    if rx <= 0.0:
        return f"M{x:g},{y:g}h{w:g}v{h:g}h{-w:g}z"
    return (
        f"M{x + rx:g},{y:g}"
        f"h{w - 2 * rx:g}"
        f"a{rx:g},{rx:g} 0 0 1 {rx:g},{rx:g}"
        f"v{h - 2 * rx:g}"
        f"a{rx:g},{rx:g} 0 0 1 -{rx:g},{rx:g}"
        f"h{-(w - 2 * rx):g}"
        f"a{rx:g},{rx:g} 0 0 1 -{rx:g},-{rx:g}"
        f"v{-(h - 2 * rx):g}"
        f"a{rx:g},{rx:g} 0 0 1 {rx:g},-{rx:g}z"
    )


def svg_to_android_xml(svg_path: str) -> str:
    tree = ET.parse(svg_path)
    root = tree.getroot()
    paths = []
    for elem in root:
        tag = elem.tag.split("}")[-1]
        if tag == "path":
            d = elem.attrib["d"]
        elif tag == "line":
            x1 = float(elem.attrib.get("x1", 0))
            y1 = float(elem.attrib.get("y1", 0))
            x2 = float(elem.attrib.get("x2", 0))
            y2 = float(elem.attrib.get("y2", 0))
            d = f"M{x1:g},{y1:g}L{x2:g},{y2:g}"
        elif tag == "circle":
            d = circle_to_path(
                float(elem.attrib.get("cx", 0)),
                float(elem.attrib.get("cy", 0)),
                float(elem.attrib.get("r", 0)),
            )
        elif tag == "rect":
            d = rect_to_path(
                float(elem.attrib.get("x", 0)),
                float(elem.attrib.get("y", 0)),
                float(elem.attrib.get("width", 0)),
                float(elem.attrib.get("height", 0)),
                float(elem.attrib.get("rx", 0)),
            )
        elif tag == "polyline":
            pts = elem.attrib["points"].strip().split()
            if not pts:
                continue
            d = "M" + " L".join(pts)
        else:
            continue
        paths.append(
            f'    <path\n'
            f'        android:pathData="{d}"\n'
            f'        android:strokeWidth="1.9"\n'
            f'        android:strokeColor="#FFFFFFFF"\n'
            f'        android:strokeLineCap="round"\n'
            f'        android:strokeLineJoin="round" />'
        )
    body = "\n".join(paths)
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
        '    android:width="24dp"\n'
        '    android:height="24dp"\n'
        '    android:viewportWidth="24"\n'
        '    android:viewportHeight="24">\n'
        f"{body}\n"
        "</vector>\n"
    )


def main():
    os.makedirs(CTRL_DRAWABLE, exist_ok=True)
    os.makedirs(AGENT_DRAWABLE, exist_ok=True)
    count = 0
    for fn in sorted(os.listdir(UI_DIR)):
        if not fn.endswith(".svg"):
            continue
        stem = fn[:-4].replace("-", "_")
        xml = svg_to_android_xml(os.path.join(UI_DIR, fn))
        for dst in (CTRL_DRAWABLE, AGENT_DRAWABLE):
            with open(os.path.join(dst, f"ic_ui_{stem}.xml"), "w", encoding="utf-8") as f:
                f.write(xml)
        count += 1
    print(f"Synced {count} Android VectorDrawable XML files to controller & agent res/drawable/")


if __name__ == "__main__":
    main()
