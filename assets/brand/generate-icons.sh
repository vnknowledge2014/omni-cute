#!/usr/bin/env bash
set -euo pipefail

BRAND_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$BRAND_DIR/../.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

cat > "$TMP_DIR/rasterize.swift" << 'SWIFT'
import AppKit
import Foundation
import WebKit

final class SvgRasterizer: NSObject, WKNavigationDelegate {
    private let webView: WKWebView
    private let outURL: URL
    private let targetSize: Int
    private var finished = false

    init(svgURL: URL, outURL: URL, size: Int) {
        self.outURL = outURL
        self.targetSize = size
        let cfg = WKWebViewConfiguration()
        self.webView = WKWebView(frame: NSRect(x: 0, y: 0, width: size, height: size), configuration: cfg)
        super.init()
        self.webView.setValue(false, forKey: "drawsBackground")
        self.webView.navigationDelegate = self
        let html = """
        <!DOCTYPE html>
        <html>
        <head>
        <meta charset="utf-8">
        <style>
          html, body {
            margin: 0; padding: 0;
            width: \(size)px; height: \(size)px;
            background: transparent;
            overflow: hidden;
          }
          img {
            display: block;
            width: \(size)px; height: \(size)px;
          }
        </style>
        </head>
        <body><img src="\(svgURL.lastPathComponent)"></body>
        </html>
        """
        let svgData = try! Data(contentsOf: svgURL)
        let b64 = svgData.base64EncodedString()
        let inlineHtml = html.replacingOccurrences(
            of: "src=\"\(svgURL.lastPathComponent)\"",
            with: "src=\"data:image/svg+xml;base64,\(b64)\""
        )
        self.webView.loadHTMLString(inlineHtml, baseURL: svgURL.deletingLastPathComponent())
    }

    func wait() {
        while !finished {
            RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.02))
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) {
            let snapCfg = WKSnapshotConfiguration()
            snapCfg.rect = CGRect(x: 0, y: 0, width: self.targetSize, height: self.targetSize)
            snapCfg.snapshotWidth = NSNumber(value: self.targetSize)
            webView.takeSnapshot(with: snapCfg) { image, err in
                if let err = err {
                    fputs("Snapshot error: \(err)\n", stderr)
                    exit(1)
                }
                guard let image = image,
                      let tiff = image.tiffRepresentation,
                      let rep = NSBitmapImageRep(data: tiff) else {
                    fputs("Bitmap conversion error\n", stderr)
                    exit(1)
                }
                let exactRep = NSBitmapImageRep(
                    bitmapDataPlanes: nil,
                    pixelsWide: self.targetSize,
                    pixelsHigh: self.targetSize,
                    bitsPerSample: 8,
                    samplesPerPixel: 4,
                    hasAlpha: true,
                    isPlanar: false,
                    colorSpaceName: .deviceRGB,
                    bytesPerRow: 0,
                    bitsPerPixel: 0
                )!
                exactRep.size = NSSize(width: self.targetSize, height: self.targetSize)
                NSGraphicsContext.saveGraphicsState()
                NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: exactRep)
                rep.draw(in: NSRect(x: 0, y: 0, width: self.targetSize, height: self.targetSize))
                NSGraphicsContext.restoreGraphicsState()
                guard let png = exactRep.representation(using: .png, properties: [:]) else {
                    fputs("PNG encode error\n", stderr)
                    exit(1)
                }
                try! png.write(to: self.outURL)
                self.finished = true
            }
        }
    }
}

let args = CommandLine.arguments
if args.count < 4 {
    fputs("Usage: rasterize <in.svg> <out.png> <size>\n", stderr)
    exit(2)
}
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let size = Int(args[3]) ?? 1024
let r = SvgRasterizer(svgURL: URL(fileURLWithPath: args[1]), outURL: URL(fileURLWithPath: args[2]), size: size)
r.wait()
SWIFT

swiftc -O "$TMP_DIR/rasterize.swift" -framework WebKit -framework AppKit -o "$TMP_DIR/rasterize"

render_svg() {
  local in_svg="$1"
  local out_png="$2"
  local px="$3"
  "$TMP_DIR/rasterize" "$in_svg" "$out_png" "$px"
}

make_icns() {
  local src_png="$1"
  local out_icns="$2"
  local iconset="$TMP_DIR/AppIcon.iconset"
  rm -rf "$iconset"
  mkdir -p "$iconset"
  for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$src_png" --out "$iconset/icon_${sz}x${sz}.png" >/dev/null
    local sz2=$((sz * 2))
    sips -z "$sz2" "$sz2" "$src_png" --out "$iconset/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "$iconset" -o "$out_icns"
}

DESKTOP_1024="$TMP_DIR/desktop_1024.png"
RUST_1024="$TMP_DIR/rust_1024.png"

render_svg "$BRAND_DIR/omni-cute-desktop.svg" "$DESKTOP_1024" 1024
render_svg "$BRAND_DIR/omni-cute-rust.svg" "$RUST_1024" 1024

make_icns "$DESKTOP_1024" "$REPO_ROOT/desktop-macos-swift/AppIcon.icns"
mkdir -p "$REPO_ROOT/desktop-rust/assets"
make_icns "$RUST_1024" "$REPO_ROOT/desktop-rust/assets/AppIcon.icns"

sips -z 256 256 "$RUST_1024" --out "$REPO_ROOT/desktop-rust/assets/omni-cute-icon-256.png" >/dev/null
sips -z 512 512 "$RUST_1024" --out "$REPO_ROOT/desktop-rust/assets/omni-cute-icon-512.png" >/dev/null
cp "$BRAND_DIR/omni-cute-rust.svg" "$REPO_ROOT/desktop-rust/assets/omni-cute.svg"

if command -v magick >/dev/null 2>&1; then
  magick "$RUST_1024" -define icon:auto-resize=256,128,64,48,32,16 "$REPO_ROOT/desktop-rust/assets/omni-cute.ico"
fi

if [ -n "${PREVIEW_DIR:-}" ]; then
  mkdir -p "$PREVIEW_DIR"
  cp "$DESKTOP_1024" "$PREVIEW_DIR/omni-cute-desktop.png"
  cp "$RUST_1024" "$PREVIEW_DIR/omni-cute-rust.png"
  render_svg "$BRAND_DIR/omni-cute-mobile.svg" "$PREVIEW_DIR/omni-cute-mobile.png" 512
  render_svg "$BRAND_DIR/omni-agent-mobile.svg" "$PREVIEW_DIR/omni-agent-mobile.png" 512
fi

ls -lh \
  "$REPO_ROOT/desktop-macos-swift/AppIcon.icns" \
  "$REPO_ROOT/desktop-rust/assets/AppIcon.icns" \
  "$REPO_ROOT/desktop-rust/assets/omni-cute-icon-256.png" \
  "$REPO_ROOT/desktop-rust/assets/omni-cute-icon-512.png" \
  "$REPO_ROOT/desktop-rust/assets/omni-cute.svg" \
  "$REPO_ROOT/desktop-rust/assets/omni-cute.ico"
