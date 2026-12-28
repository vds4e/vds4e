#!/usr/bin/env python3
"""Generate the README hero images (docs/assets/hero-*.svg).

Run from anywhere: python3 docs/assets/generate_hero.py (requires Pillow).
The output is self-contained: the logo is embedded as data URIs and there are no
scripts, external fonts or remote references. The waveforms are computed from
the byte values below, so change the bytes rather than the path data.
"""
import base64
import io
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
BRAND = HERE.parents[1] / "apps/vds-web/src/assets/brand"

SANS = "ui-sans-serif,system-ui,-apple-system,'Segoe UI',Helvetica,Arial,sans-serif"
MONO = "ui-monospace,SFMono-Regular,Menlo,Consolas,'Liberation Mono',monospace"

THEMES = {
    "dark": dict(bg="#0b1220", bg2="#121a28", panel="#0f1828", line="#24324a", grid="#16213a",
                 ink="#eef2f8", muted="#9aa9c0", faint="#5d6e8b", cyan="#55c2d6",
                 steel="#6f93c4", trace="#1f3252", fill="#14253c"),
    "light": dict(bg="#f7f9fc", bg2="#eef2f7", panel="#ffffff", line="#cfd8e6", grid="#e6ebf3",
                  ink="#111b2d", muted="#465672", faint="#72819b", cyan="#0e7490",
                  steel="#3f649c", trace="#d3ddeb", fill="#e8eef7"),
}


def logo_parts(theme):
    """Mark and wordmark cropped from the brand logo (the small tagline is left out)."""
    logo = Image.open(BRAND / f"vds4e-logo-{theme}-transparent.png").convert("RGBA")
    parts = []
    # Mark and wordmark sit left and right of x=800; the tagline starts below y=490.
    for region, height in (((0, 0, 800, logo.height), 150), ((800, 0, logo.width, 490), 100)):
        part = logo.crop(region)
        crop = part.crop(part.getchannel("A").point(lambda a: 255 if a > 40 else 0).getbbox())
        crop = crop.resize((round(crop.width * height / crop.height), height), Image.LANCZOS)
        buffer = io.BytesIO()
        crop.quantize(64, method=Image.Quantize.FASTOCTREE).save(buffer, "PNG", optimize=True)
        uri = "data:image/png;base64," + base64.b64encode(buffer.getvalue()).decode()
        parts.append((uri, crop.width / crop.height))
    return parts


def logo(theme, x, y, height):
    (mark, mark_ratio), (word, word_ratio) = logo_parts(theme)
    mark_w = height * mark_ratio
    word_h = height * 0.56
    return (
        f'<image x="{x}" y="{y}" width="{mark_w:.1f}" height="{height}" href="{mark}"/>'
        f'<image x="{x + mark_w + height * 0.16:.1f}" y="{y + height * 0.22:.1f}" '
        f'width="{word_h * word_ratio:.1f}" height="{word_h:.1f}" href="{word}"/>'
    )


def text(x, y, value, size, color, *, mono=False, weight=400, anchor="start", spacing=0):
    return (
        f'<text x="{x}" y="{y}" font-family="{MONO if mono else SANS}" font-size="{size}" '
        f'font-weight="{weight}" letter-spacing="{spacing}" text-anchor="{anchor}" '
        f'fill="{color}">{value}</text>'
    )


def path(d, color, width=2, extra=""):
    return f'<path d="{d}" fill="none" stroke="{color}" stroke-width="{width}" {extra}/>'


def levels(points, high, low):
    """Step waveform from [(x, level), ...]; each entry holds its level until the next."""
    y = lambda level: high if level else low
    d = f"M{points[0][0]:.1f} {y(points[0][1])}"
    previous = points[0][1]
    for x, level in points[1:]:
        d += f"H{x:.1f}"
        if level != previous:
            d += f"V{y(level)}"
        previous = level
    return d


def spi(t, x, y, width, row, label_size):
    """SPI mode 0, MSB first: opcode 0x9F out, then the first JEDEC ID byte 0x20 in."""
    label_w = label_size * 3.6
    x0, x1 = x + label_w, x + width
    lead = 14
    bit = (x1 - x0 - 2 * lead) / 16
    edge = lambda i: x0 + lead + i * bit  # start of bit cell i (falling edge of SCLK)
    mosi = [(0x9F >> (7 - i)) & 1 for i in range(8)]
    miso = [(0x20 >> (7 - i)) & 1 for i in range(8)]
    amp = row * 0.55
    out = []
    for i in range(16):  # sampling instants: rising edges, mid-cell
        out.append(path(f"M{edge(i) + bit / 2:.1f} {y - 4}V{y + 3 * row + amp + 4}", t["grid"], 1))
    cs = [(x0, 1), (x0 + lead * 0.4, 0), (x1 - lead * 0.4, 1), (x1, 1)]
    sclk = [(x0, 0)]
    for i in range(16):
        sclk += [(edge(i) + bit / 2, 1), (edge(i + 1), 0)]
    sclk.append((x1, 0))
    data_out = [(x0, 0)] + [(edge(i), v) for i, v in enumerate(mosi)] + [(edge(8), 0), (x1, 0)]
    data_in = [(x0, 0)] + [(edge(8 + i), v) for i, v in enumerate(miso)] + [(edge(16), 0), (x1, 0)]
    for index, (name, points, color) in enumerate(
        (("CS#", cs, t["muted"]), ("SCLK", sclk, t["steel"]),
         ("MOSI", data_out, t["cyan"]), ("MISO", data_in, t["cyan"]))
    ):
        top = y + index * row
        out.append(text(x, top + amp * 0.85, name, label_size, t["muted"], mono=True))
        out.append(path(levels(points, round(top, 1), round(top + amp, 1)), color, 2,
                        'stroke-linejoin="miter"'))
    base = y + 4 * row + label_size * 0.4
    out.append(text(edge(4), base, "0x9F  read ID", label_size, t["ink"], mono=True, anchor="middle"))
    out.append(text(edge(12), base, "0x20", label_size, t["ink"], mono=True, anchor="middle"))
    return "".join(out)


def i2c(t, x, y, width, row, label_size):
    """I2C: START, address 0x50 with write bit, ACK from the device, STOP."""
    label_w = label_size * 3.6
    x0, x1 = x + label_w, x + width
    lead = 26
    bit = (x1 - x0 - 2 * lead) / 9
    cell = lambda i: x0 + lead + i * bit
    bits = [1, 0, 1, 0, 0, 0, 0, 0, 0]  # 1010000, R/W=0, ACK=0
    amp = row * 0.55
    # SDA only changes while SCL is low, except for START (falls) and STOP (rises).
    scl = [(x0, 1), (x0 + lead * 0.75, 0)]
    for i in range(9):
        scl += [(cell(i) + bit * 0.4, 1), (cell(i) + bit * 0.85, 0)]
    scl += [(cell(9) + lead * 0.35, 1), (x1, 1)]
    sda = [(x0, 1), (x0 + lead * 0.35, 0)]
    sda += [(cell(i) + bit * 0.1, v) for i, v in enumerate(bits)]
    sda += [(cell(9) + bit * 0.1, 0), (cell(9) + lead * 0.7, 1), (x1, 1)]
    out = []
    for index, (name, points, color) in enumerate((("SCL", scl, t["steel"]), ("SDA", sda, t["cyan"]))):
        top = y + index * row
        out.append(text(x, top + amp * 0.85, name, label_size, t["muted"], mono=True))
        out.append(path(levels(points, round(top, 1), round(top + amp, 1)), color, 2))
    base = y + 2 * row + label_size * 0.4
    out.append(text(cell(3.5), base, "0x50 + W", label_size, t["ink"], mono=True, anchor="middle"))
    out.append(text(cell(8.5), base, "ACK", label_size, t["ink"], mono=True, anchor="middle"))
    return "".join(out)


def register(t, x, y, width, size):
    """Status register of the bundled MT25QL256 model, WIP set."""
    names = ["SRWD", "BP3", "TB", "BP2", "BP1", "BP0", "WEL", "WIP"]
    cell = width / 8
    out = []
    for i, name in enumerate(names):
        active = i == 7
        cx = x + i * cell
        out.append(f'<rect x="{cx:.1f}" y="{y}" width="{cell:.1f}" height="{size * 3}" '
                   f'fill="{t["fill"] if active else "none"}" stroke="{t["line"]}"/>')
        out.append(text(f"{cx + cell / 2:.1f}", y + size * 1.15, name, size * 0.85, t["muted"],
                        mono=True, anchor="middle"))
        out.append(text(f"{cx + cell / 2:.1f}", y + size * 2.5, "1" if active else "0", size,
                        t["cyan"] if active else t["faint"], mono=True, anchor="middle"))
    return "".join(out)


def backdrop(t, w, h, traces):
    out = [
        f'<defs><pattern id="g" width="32" height="32" patternUnits="userSpaceOnUse">'
        f'<path d="M32 0H0V32" fill="none" stroke="{t["grid"]}" stroke-width="1"/></pattern>'
        f'<clipPath id="c"><rect width="{w}" height="{h}" rx="14"/></clipPath></defs>',
        f'<g clip-path="url(#c)"><rect width="{w}" height="{h}" fill="{t["bg"]}"/>',
        f'<rect width="{w}" height="{h}" fill="url(#g)" opacity="0.6"/>',
    ]
    for d, vias in traces:
        out.append(path(d, t["trace"], 3, 'stroke-linecap="round" stroke-linejoin="round"'))
        for vx, vy in vias:
            out.append(f'<circle cx="{vx}" cy="{vy}" r="6" fill="{t["bg"]}" '
                       f'stroke="{t["trace"]}" stroke-width="3"/>')
    out.append("</g>")
    out.append(f'<rect x="0.5" y="0.5" width="{w - 1}" height="{h - 1}" rx="14" fill="none" '
               f'stroke="{t["line"]}"/>')
    return "".join(out)


def panel(t, x, y, w, h, title, note, size):
    return (
        f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="10" fill="{t["panel"]}" '
        f'stroke="{t["line"]}"/>'
        + text(x + 20, y + size * 1.9, title, size, t["ink"], mono=True, weight=600)
        + text(x + w - 20, y + size * 1.9, note, size, t["faint"], mono=True, anchor="end")
    )


def document(w, h, body):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" '
        f'role="img" aria-label="VDS4E: virtual SPI, I2C, GPIO, UART and Ethernet devices behind '
        f'standard Linux interfaces">{body}</svg>\n'
    )


def wide(theme):
    t, w, h = THEMES[theme], 1280, 520
    traces = [
        ("M0 452H150L186 488H420", [(420, 488)]),
        ("M0 478H128L164 514H190", []),
        ("M520 0V26L546 52H600", [(600, 52)]),
        ("M1280 494H1232L1206 520", []),
    ]
    body = [backdrop(t, w, h, traces), logo(theme, 56, 52, 92)]
    body.append(text(56, 222, "Embedded Linux apps,", 41, t["ink"], weight=700))
    body.append(text(56, 274, "without the board.", 41, t["ink"], weight=700))
    body.append(text(56, 336, "Virtual peripherals behind standard", 23, t["muted"]))
    body.append(text(56, 368, "Linux device interfaces.", 23, t["muted"]))
    for i, node in enumerate(("/dev/spidevX.Y", "/dev/i2c-N", "/dev/gpiochipN")):
        body.append(text(56 + (0, 190, 320)[i], 422, node, 19, t["cyan"], mono=True))
    for i, node in enumerate(("/dev/pts/N", "TAP vdsN")):
        body.append(text(56 + (0, 190)[i], 452, node, 19, t["cyan"], mono=True))

    px, pw = 640, 592
    body.append(panel(t, px, 40, pw, 206, "SPI  mode 0", "MT25QL256 model", 15))
    body.append(spi(t, px + 20, 88, pw - 40, 33, 14))
    body.append(panel(t, px, 262, pw, 118, "I\u00b2C", "AT24C256 model", 15))
    body.append(i2c(t, px + 20, 304, pw - 40, 25, 14))
    body.append(panel(t, px, 396, pw, 92, "STATUS_REGISTER", "0x0000 = 0x01", 15))
    body.append(register(t, px + 20, 434, pw - 40, 13))
    return document(w, h, "".join(body))


def narrow(theme):
    t, w, h = THEMES[theme], 720, 800
    traces = [("M720 40H676L640 76V118", [(640, 118)]), ("M720 76H694L676 94V100", [])]
    body = [backdrop(t, w, h, traces), logo(theme, 40, 40, 100)]
    body.append(text(40, 232, "Embedded Linux apps,", 49, t["ink"], weight=700))
    body.append(text(40, 296, "without the board.", 49, t["ink"], weight=700))
    body.append(text(40, 354, "Virtual peripherals behind standard", 31, t["muted"]))
    body.append(text(40, 394, "Linux device interfaces.", 31, t["muted"]))
    for i, node in enumerate(("/dev/spidevX.Y", "/dev/i2c-N", "/dev/gpiochipN")):
        body.append(text((40, 280, 450)[i], 450, node, 23, t["cyan"], mono=True))
    for i, node in enumerate(("/dev/pts/N", "TAP vdsN")):
        body.append(text((40, 280)[i], 490, node, 23, t["cyan"], mono=True))
    body.append(panel(t, 24, 524, 672, 252, "SPI  mode 0", "MT25QL256", 22))
    body.append(spi(t, 46, 582, 628, 40, 21))
    return document(w, h, "".join(body))


for name, build in (("hero", wide), ("hero-narrow", narrow)):
    for theme in THEMES:
        (HERE / f"{name}-{theme}.svg").write_text(build(theme), encoding="utf-8")
