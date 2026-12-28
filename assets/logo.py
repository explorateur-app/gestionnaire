"""Dessine le logo (un battement sur un soleil couchant) à chaque taille, puis l'assemble en logo.ico."""
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter

HERE = Path(__file__).parent
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
TOP, BOTTOM = 0xFFB020, 0xF0532D


def draw(size):
    small = size <= 32
    n = max(size * 8, 512)
    u = n / 256
    out = Image.new("RGBA", (n, n))

    def shape(paint):
        m = Image.new("L", (n, n))
        paint(ImageDraw.Draw(m))
        return m

    def lay(mask, color, alpha=1.0):
        layer = color if isinstance(color, Image.Image) else Image.new("RGB", (n, n), color)
        layer = layer.convert("RGBA")
        layer.putalpha(mask.point(lambda v: int(v * alpha)))
        out.alpha_composite(layer)

    # Petites tailles : le carré remplit toute la place et les traits s'épaississent.
    edge = 4 if small else 14
    box = shape(lambda d: d.rounded_rectangle([edge * u, edge * u, (256 - edge) * u, (256 - edge) * u], 62 * u, fill=255))
    t = np.linspace(0, 1, n)[:, None].repeat(n, 1)
    ramp = np.dstack([(TOP >> k & 255) * (1 - t) + (BOTTOM >> k & 255) * t for k in (16, 8, 0)])
    if not small:
        shade = Image.new("L", (n, n))
        shade.paste(box.filter(ImageFilter.GaussianBlur(7 * u)), (0, int(5 * u)))
        lay(shade, "#3c1204", 0.35)
    lay(box, Image.fromarray(ramp.astype("uint8"), "RGB"))
    if not small:
        # Un reflet sur le haut, coupé en courbe.
        gloss = shape(lambda d: d.ellipse([-60 * u, -190 * u, 316 * u, 112 * u], fill=255))
        lay(ImageChops.multiply(gloss, box), "white", 0.10)

    # Le même tracé que `mark` dans paint.rs, sur une grille de 22.
    line = [(3.6, 12.0), (7.0, 12.0), (9.2, 6.0), (12.6, 16.6), (14.8, 12.0), (18.4, 12.0)]
    k, w = (256 - 2 * edge) / 22, 30 if small else 23
    at = [((edge + x * k) * u, (edge + y * k) * u) for x, y in line]

    def pulse(d):
        d.line(at, fill=255, width=int(w * u), joint="curve")
        for x, y in at:
            d.ellipse([x - w * u / 2, y - w * u / 2, x + w * u / 2, y + w * u / 2], fill=255)

    if not small:
        soft = Image.new("L", (n, n))
        soft.paste(shape(pulse).filter(ImageFilter.GaussianBlur(5 * u)), (0, int(5 * u)))
        lay(ImageChops.multiply(soft, box), "#7a1c08", 0.35)
    lay(shape(pulse), "white")
    return out.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    images = {s: draw(s) for s in SIZES}
    images[256].save(HERE / "logo.ico", sizes=[(s, s) for s in SIZES], append_images=[images[s] for s in SIZES[:-1]])
    draw(512).save(HERE / "logo.png")
