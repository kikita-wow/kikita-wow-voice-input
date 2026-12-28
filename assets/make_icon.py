# icon.svg -> icon.ico: uv run --no-project --with resvg-py --with pillow python assets/make_icon.py
import io, os, struct
import resvg_py
from PIL import Image

here = os.path.dirname(os.path.abspath(__file__))
svg = open(os.path.join(here, "icon.svg"), encoding="utf-8").read()
# В значке у часов поля съедают рисунок: на мелких размерах знак занимает почти всю подложку.
small = svg.replace("translate(4 4)", "translate(1 1) scale(1.25)")
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
images = []
for s in sizes:
    big = bytes(resvg_py.svg_to_bytes(svg_string=small if s <= 32 else svg, width=s * 4, height=s * 4))
    out = io.BytesIO()
    Image.open(io.BytesIO(big)).convert("RGBA").resize((s, s), Image.LANCZOS).save(out, "PNG")
    images.append(out.getvalue())
offset = 6 + 16 * len(sizes)
with open(os.path.join(here, "icon.ico"), "wb") as f:
    f.write(struct.pack("<HHH", 0, 1, len(sizes)))
    for s, png in zip(sizes, images):
        f.write(struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(png), offset))
        offset += len(png)
    f.writelines(images)
