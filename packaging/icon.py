#!/usr/bin/env python3
"""Regenerate assets/pick-me.svg. Run from the repository root."""

import colorsys
import math
import pathlib

SIZE = 44.0
CENTRE = SIZE / 2
INNER, OUTER = 6.0, 19.5
SEGMENTS = 36
GAP_DEGREES = 0.35


def point(radius: float, angle: float) -> tuple[float, float]:
    return CENTRE + radius * math.cos(angle), CENTRE + radius * math.sin(angle)


def wedge(index: int) -> str:
    start = math.radians(360 * index / SEGMENTS + GAP_DEGREES)
    end = math.radians(360 * (index + 1) / SEGMENTS - GAP_DEGREES)
    hue = 360 * (index + 0.5) / SEGMENTS
    r, g, b = colorsys.hsv_to_rgb(hue / 360.0, 0.8, 1.0)
    fill = "#%02x%02x%02x" % (round(r * 255), round(g * 255), round(b * 255))
    x0, y0 = point(INNER, start)
    x1, y1 = point(OUTER, start)
    x2, y2 = point(OUTER, end)
    x3, y3 = point(INNER, end)
    path = (
        f"M{x0:.2f} {y0:.2f} L{x1:.2f} {y1:.2f} "
        f"A{OUTER:.2f} {OUTER:.2f} 0 0 1 {x2:.2f} {y2:.2f} "
        f"L{x3:.2f} {y3:.2f} A{INNER:.2f} {INNER:.2f} 0 0 0 {x0:.2f} {y0:.2f} Z"
    )
    return f'  <path fill="{fill}" d="{path}"/>'


def main() -> None:
    lines = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 44 44" width="44" height="44">']
    lines.extend(wedge(index) for index in range(SEGMENTS))
    lines.append('  <circle cx="22" cy="22" r="6" fill="#ffffff"/>')
    lines.append("</svg>")
    out = pathlib.Path("assets/pick-me.svg")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
