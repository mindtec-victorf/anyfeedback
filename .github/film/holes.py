"""Find, in the frames of an opening canvas, an open red artboard that a dark patch covers in part."""
from PIL import Image


def holes(path, rects):
    """Return `{artboard: share of it that is dark}` for each artboard of `rects`, {id: [left, top, right, bottom]} in px of a 1600x900 window, that shows its red picture and a dark patch at once."""
    im = Image.open(path).convert("RGB")
    k, out = im.width / 1600, {}
    for i, (l, t, r, b) in rects.items():
        box = [round(v * k) for v in (max(l + 8, 0), max(t + 8, 56), min(r - 8, 1592), min(b - 8, 815))]
        if box[2] - box[0] < 20 or box[3] - box[1] < 15:
            continue
        px = list(im.crop(box).getdata())
        lit, dark = sum(p[0] > 190 and p[1] < 20 for p in px) / len(px), sum(sum(p) < 80 and p[0] < 40 for p in px) / len(px)
        if lit > 0.1 and dark > 0.01:
            out[i] = round(dark, 3)
    return out
