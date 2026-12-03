"""Dessine zyvro.ico (l'icône de l'exécutable) d'après le logo de l'app
(assets.rs, LOGO_SVG) : carré sombre arrondi, Z blanc, anneau en dégradé
cyan → bleu → violet. Dessiné en grand puis réduit, pour chaque taille.

    python make_icon.py        (depuis ce dossier ; il faut Pillow)
"""
from PIL import Image, ImageDraw

BIG = 1024
K = BIG / 32  # le logo est dessiné sur 32 unités


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def gradient(t):
    """Le dégradé du logo : #3EE5F8 → #2E7CFF (à 55 %) → #8A33FF."""
    cyan, blue, violet = (0x3E, 0xE5, 0xF8), (0x2E, 0x7C, 0xFF), (0x8A, 0x33, 0xFF)
    return lerp(cyan, blue, t / 0.55) if t <= 0.55 else lerp(blue, violet, (t - 0.55) / 0.45)


def draw():
    img = Image.new("RGBA", (BIG, BIG), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # Le carré : rx 8, fond #14161C, bord #2A2F3A.
    d.rounded_rectangle([0.25 * K, 0.25 * K, 31.75 * K, 31.75 * K], radius=8 * K, fill=(0x14, 0x16, 0x1C, 255), outline=(0x2A, 0x2F, 0x3A, 255), width=round(0.5 * K))
    # Le Z : M7.5 7.5 H24.5 V10.4 L12.6 21.1 H16 V24 H7.5 V21.4 L19.2 10.4 H7.5 Z
    z = [(7.5, 7.5), (24.5, 7.5), (24.5, 10.4), (12.6, 21.1), (16, 21.1), (16, 24), (7.5, 24), (7.5, 21.4), (19.2, 10.4), (7.5, 10.4)]
    d.polygon([(x * K, y * K) for x, y in z], fill=(255, 255, 255, 255))
    # L'anneau : centre (21.7, 21.3), rayon 3.4, trait 2.8, dégradé en diagonale.
    ring = Image.new("RGBA", (BIG, BIG), (0, 0, 0, 0))
    mask = Image.new("L", (BIG, BIG), 0)
    m = ImageDraw.Draw(mask)
    cx, cy, r, w = 21.7 * K, 21.3 * K, 3.4 * K, 2.8 * K
    m.ellipse([cx - r - w / 2, cy - r - w / 2, cx + r + w / 2, cy + r + w / 2], fill=255)
    m.ellipse([cx - r + w / 2, cy - r + w / 2, cx + r - w / 2, cy + r - w / 2], fill=0)
    x0, y0, span = cx - r - w / 2, cy - r - w / 2, 2 * (r + w / 2)
    px = ring.load()
    for y in range(int(y0), int(y0 + span) + 1):
        for x in range(int(x0), int(x0 + span) + 1):
            t = min(max(((x - x0) + (y - y0)) / (2 * span), 0.0), 1.0)
            px[x, y] = gradient(t) + (255,)
    img.paste(ring, (0, 0), mask)
    return img


if __name__ == "__main__":
    big = draw()
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    big.resize((256, 256), Image.LANCZOS).save("zyvro.ico", sizes=[(s, s) for s in sizes])
    big.resize((256, 256), Image.LANCZOS).save("zyvro-256.png")
    print("zyvro.ico :", ", ".join(f"{s}px" for s in sizes))
    # macOS : la grille d'Apple laisse une marge autour du carré (824 px sur
    # 1024) ; tools/dist-macos.sh en tire le .icns avec sips et iconutil.
    mac = Image.new("RGBA", (BIG, BIG), (0, 0, 0, 0))
    mac.paste(big.resize((824, 824), Image.LANCZOS), (100, 100))
    mac.save("zyvro-mac.png")
    print("zyvro-mac.png : 1024 px")
