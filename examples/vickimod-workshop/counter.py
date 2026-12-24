"""Generate the workshop's original steel service counter as a Wavefront OBJ."""
from pathlib import Path
import sys


def counter():
    lines = []
    first = 1

    def box(material, x, y, z, width, depth, height):
        nonlocal first
        lines.append("usemtl " + material)
        for h in (z, z + height):
            for a, b in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
                lines.append(f"v {x + a * width / 2:.4f} {y + b * depth / 2:.4f} {h:.4f}")
        for face in ((0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4),
                     (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)):
            lines.append("f " + " ".join(str(first + n) for n in face))
        first += 8

    box("ink", 0, 0, 0, 1.52, .68, .12)
    box("blue", 0, 0, .1, 1.60, .76, .84)
    box("white", 0, 0, .89, 1.62, .78, .045)
    box("ink", 0, 0, .935, 1.68, .84, .065)
    box("steel", 0, 0, 1, 1.68, .84, .04)
    for side in (-1, 1):
        for x in (-.765, .765):
            box("steel", x, side * .385, .1, .065, .03, .795)
        # Four drawers with inset faces and bright handles on each side.
        for i in range(4):
            z = .135 + i * .183
            box("ink", side * .29, side * .381, z, .82, .018, .176)
            box("blue", side * .29, side * .395, z + .01, .79, .015, .15)
            box("steel", side * .29, side * .41, z + .105, .51, .018, .034)
        x = -.42 * side
        box("ink", x, side * .39, .22, .47, .024, .56)
        for i in range(3):
            box("gold", x, side * .41, .60 - i * .09, .30, .018, .04)
        box("white", x, side * .41, .27, .30, .018, .055)
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    with Path(sys.argv[1]).open("x", encoding="ascii", newline="\n") as output:
        output.write(counter())
