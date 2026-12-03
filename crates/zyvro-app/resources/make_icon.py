"""Dessine les icônes d'Atlas Editor d'après le logo de l'app (assets.rs,
LOGO_SVG) : carré sombre arrondi, un A blanc dont la barre est un orbe, anneau
en dégradé cyan → bleu → violet (le globe que porte Atlas). Dessiné en grand
puis réduit, pour chaque taille.

    python make_icon.py        (depuis ce dossier ; il faut Pillow)

atlas-editor.ico : l'exécutable Windows. atlas-editor-mac.png : la source du
.icns de macOS (tools/dist-macos.sh), avec la marge de la grille d'Apple.
"""
from PIL import Image, ImageDraw

BIG = 1024
K = BIG / 32  # le logo est dessiné sur 32 unités

# Le A, sans barre : ses deux jambes se rejoignent en un sommet plat.
A = [(6.8, 24.5), (13.6, 7.5), (18.4, 7.5), (25.2, 24.5), (21.4, 24.5), (16, 11), (10.6, 24.5)]
# L'orbe : centre, rayon, trait.
ORB = (16, 19.3, 2.2, 1.9)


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
    d.polygon([(x * K, y * K) for x, y in A], fill=(255, 255, 255, 255))
    # L'orbe, en dégradé dans la diagonale.
    ring = Image.new("RGBA", (BIG, BIG), (0, 0, 0, 0))
    mask = Image.new("L", (BIG, BIG), 0)
    m = ImageDraw.Draw(mask)
    cx, cy, r, w = (v * K for v in ORB)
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
    big.resize((256, 256), Image.LANCZOS).save("atlas-editor.ico", sizes=[(s, s) for s in sizes])
    print("atlas-editor.ico :", ", ".join(f"{s}px" for s in sizes))
    # macOS : la grille d'Apple laisse une marge autour du carré (824 px sur 1024).
    mac = Image.new("RGBA", (BIG, BIG), (0, 0, 0, 0))
    mac.paste(big.resize((824, 824), Image.LANCZOS), (100, 100))
    mac.save("atlas-editor-mac.png")
    print("atlas-editor-mac.png : 1024 px")
    # Pour le README et la release : le logo seul, 256 px.
    big.resize((256, 256), Image.LANCZOS).save("../../../docs/logo.png")
    print("docs/logo.png : 256 px")
