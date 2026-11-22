"""Genera assets/rayo.ico (rayo naranja sobre cuadrado oscuro).

Uso: python assets/icon.py
Cada tamano se dibuja aparte a 8x y se reduce, para que el de 16 px no quede borroso.
"""

from pathlib import Path

from PIL import Image, ImageDraw

BG = (0x0F, 0x11, 0x15, 255)       # fondo de la terminal
EDGE = (0x2A, 0x2E, 0x36, 255)     # borde sutil para fondos oscuros
TOP = (0xF2, 0xA0, 0x74, 255)      # degradado del rayo
BOTTOM = (0xD9, 0x77, 0x57, 255)   # color del cursor

# Rayo en coordenadas 0..1.
BOLT = [
    (0.55, 0.07), (0.25, 0.55), (0.46, 0.55), (0.37, 0.93),
    (0.77, 0.41), (0.55, 0.41), (0.74, 0.07),
]

SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
SS = 8


def render(size: int) -> Image.Image:
    n = size * SS
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    r = int(n * 0.22)
    d.rounded_rectangle((0, 0, n - 1, n - 1), radius=r, fill=EDGE)
    b = max(SS, int(n * 0.025))
    d.rounded_rectangle((b, b, n - 1 - b, n - 1 - b), radius=r - b, fill=BG)

    # Degradado vertical recortado con la mascara del rayo.
    grad = Image.new("RGBA", (n, n))
    gd = ImageDraw.Draw(grad)
    for y in range(n):
        t = y / (n - 1)
        gd.line((0, y, n, y), fill=tuple(int(TOP[i] + (BOTTOM[i] - TOP[i]) * t) for i in range(4)))
    mask = Image.new("L", (n, n), 0)
    # En tamanos chicos el rayo ocupa mas para que se lea.
    k = 1.08 if size <= 24 else 1.0
    pts = [((x - 0.5) * k * n + n / 2, (y - 0.5) * k * n + n / 2) for x, y in BOLT]
    ImageDraw.Draw(mask).polygon(pts, fill=255)
    img.paste(grad, (0, 0), mask)
    return img.resize((size, size), Image.LANCZOS)


def main() -> None:
    out = Path(__file__).with_name("rayo.ico")
    imgs = [render(s) for s in SIZES]
    imgs[-1].save(out, format="ICO", sizes=[(s, s) for s in SIZES], append_images=imgs[:-1])
    imgs[-1].save(out.with_name("rayo-256.png"))
    print(f"{out} ({out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
