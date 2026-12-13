#!/usr/bin/env python3
"""Rebuild the AppWrap carton icons (development only; requires Pillow)."""

from __future__ import annotations

import argparse
from io import BytesIO
from pathlib import Path
import struct

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
ICO_SIZES = (16, 32, 48, 64, 128, 256)
PAF_SIZES = (16, 32, 75, 128, 256)


def carton(size: int) -> Image.Image:
    if size == 16:
        # Pixel-aligned small mark: no bevels or slivers that disappear at 100% DPI.
        image = Image.new("RGBA", (16, 16))
        draw = ImageDraw.Draw(image)
        draw.polygon([(8, 0), (15, 4), (15, 11), (8, 15), (0, 11), (0, 4)], "#17284F")
        draw.polygon([(8, 1), (14, 4), (8, 7), (1, 4)], "#78C6FF")
        draw.polygon([(1, 5), (7, 8), (7, 13), (1, 10)], "#4A97EF")
        draw.polygon([(8, 8), (14, 5), (14, 10), (8, 13)], "#2665C1")
        draw.polygon([(4, 3), (6, 2), (12, 5), (10, 6)], "#FFF3CD")
        draw.polygon([(10, 7), (12, 6), (12, 9), (10, 10)], "#FFD582")
        return image

    canvas = Image.new("RGBA", (size * 4, size * 4))
    draw = ImageDraw.Draw(canvas)
    factor = size * 4 / 64

    def poly(points: list[tuple[int, int]], fill: str) -> None:
        draw.polygon([(round(x * factor), round(y * factor)) for x, y in points], fill)

    # Closed carton. The warm tape turns from the lid onto one face.
    poly([(32, 3), (60, 17), (60, 47), (32, 62), (4, 47), (4, 17)], "#17284F")
    poly([(32, 6), (56, 18), (32, 30), (8, 18)], "#78C6FF")
    poly([(8, 21), (30, 32), (30, 57), (8, 45)], "#4A97EF")
    poly([(34, 32), (56, 21), (56, 45), (34, 57)], "#2665C1")
    poly([(19, 13), (28, 8), (50, 21), (41, 26)], "#FFF3CD")
    poly([(41, 28), (50, 24), (50, 36), (41, 41)], "#FFD582")
    return canvas.resize((size, size), Image.Resampling.LANCZOS)


def png(image: Image.Image) -> bytes:
    stream = BytesIO()
    image.save(stream, format="PNG", optimize=True)
    return stream.getvalue()


def dib(image: Image.Image) -> bytes:
    width, height = image.size
    rgba = image.tobytes("raw", "BGRA")
    row = width * 4
    xor = b"".join(rgba[y * row : (y + 1) * row] for y in range(height - 1, -1, -1))
    mask_row = (width + 31) // 32 * 4
    mask = bytearray(mask_row * height)
    for y in range(height):
        for x in range(width):
            if rgba[(y * width + x) * 4 + 3] == 0:
                mask[(height - y - 1) * mask_row + x // 8] |= 128 >> (x % 8)
    header = struct.pack("<IiiHHIIiiII", 40, width, height * 2, 1, 32, 0, len(xor), 0, 0, 0, 0)
    return header + xor + mask


def ico(images: dict[int, Image.Image]) -> bytes:
    header = struct.pack("<HHH", 0, 1, len(ICO_SIZES))
    offset = len(header) + len(ICO_SIZES) * 16
    entries, frames = [], []
    for size in ICO_SIZES:
        frame = dib(images[size])
        entries.append(struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(frame), offset))
        frames.append(frame)
        offset += len(frame)
    return b"".join([header, *entries, *frames])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="compare without writing files")
    args = parser.parse_args()
    images = {size: carton(size) for size in set(ICO_SIZES + PAF_SIZES)}
    ui = ROOT / "ui/icons"
    archive = ico(images)
    files = {
        ui / "icon.ico": archive,
        ROOT / "crates/portable-launcher/icon.ico": archive,
        **{ui / f"appicon_{size}.png": png(images[size]) for size in PAF_SIZES},
        ui / "32x32.png": png(images[32]),
        ui / "128x128.png": png(images[128]),
        ui / "128x128@2x.png": png(images[256]),
    }
    for path, data in files.items():
        if args.check:
            if path.read_bytes() != data:
                raise SystemExit(f"{path.relative_to(ROOT)} does not match the icon source.")
        else:
            path.write_bytes(data)


if __name__ == "__main__":
    main()
