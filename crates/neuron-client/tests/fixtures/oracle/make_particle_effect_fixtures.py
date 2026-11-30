"""Writes particle_effect.list, the P5.6 space particle effect oracle inputs
(CppSource/Oracle/oracle_particle_effect.cpp, crates/neuron-client/tests/support/particle_effect.rs).

The particle library is particle_sim's first case (make_particle_fixtures.py's sim_basic: the
effect "sparks"). Effects that a walk reaches stay off screen (behind the camera), so the walk
never reaches BuildGeometry's draw; the visibility test runs directly on effects in front,
which no walk reaches. The radius is dumped once Start has set it (+0x7c bit 4): the
constructor leaves it as the heap held it.

Run from this directory: python make_particle_effect_fixtures.py
"""

import importlib.util
import os
import struct

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("make_particle_fixtures",
                                               os.path.join(HERE, "make_particle_fixtures.py"))
pf = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(pf)


def h(value):
    return "%08x" % struct.unpack("<I", struct.pack("<f", value))[0]


def floats(values):
    return ",".join(h(v) for v in values)


ALE = pf.sim_basic()[0]
SPARKS = "%08x" % pf.name_hash(b"sparks")
MISSING = "%08x" % pf.name_hash(b"no_such_effect")
DT = h(1.0 / 30.0)
CAM = "cam %s %s %s %s" % (floats([1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]), h(1.0),
                           floats([0.70710677, 0.0, 0.70710677]), floats([0.0, 0.8, 0.6]))
T = 5


def at(x, y, z):
    return floats([1, 0, 0, 0, 1, 0, 0, 0, 1, x, y, z])


def typ(off=1, upd=1, near=1000.0, far=2000.0, prio=1.0, gprio=0.0, radius=30.0, run=-1.0, t=T):
    return "type %d %d %d %s %s %s %s %s %s" % (t, off, upd, h(near), h(far), h(prio), h(gprio), h(radius),
                                                h(run))


def look(i, name, crc):
    return "look %d %s %s" % (i, name.hex(), crc)


def walks(n, dt=DT):
    return ["walk %d %s" % (T, dt)] * n


BEHIND = at(0.0, 0.0, 100.0)
FRONT = at(0.0, 0.0, -100.0)

CASES = [
    # Started off screen with EXIST_OFFSCREEN and UPDATE_OFFSCREEN: made on the first tick and
    # stepped; killed, it winds down for a second (the emitter stops), and goes when it ends.
    [ALE, CAM, typ(), look(0, b"sparks", SPARKS), "pe 0 " + BEHIND, "start 0 %d 0 -" % T, "release 0"]
    + walks(3) + ["kill 0"] + walks(40),
    # A run time of 0.1 s ends the effect by itself.
    [ALE, CAM, typ(run=0.1), look(0, b"sparks", SPARKS), "pe 0 " + BEHIND, "start 0 %d 0 -" % T, "release 0"]
    + walks(5),
    # Off screen without UPDATE_OFFSCREEN: nothing is made, the tick answers 0; with neither flag
    # the walk kills it.
    [ALE, CAM, typ(upd=0), look(0, b"sparks", SPARKS), "pe 0 " + BEHIND, "start 0 %d 0 -" % T,
     "tick 0 " + DT, "visible 0", "tick 0 " + DT]
    + walks(1) + [typ(off=0, upd=0)] + walks(1) + ["release 0"],
    # In front: visible, so a direct tick makes and steps it; intensity and LOD clamped.
    [ALE, CAM, typ(off=0, upd=0), look(0, b"sparks", SPARKS), "pe 0 " + FRONT, "start 0 %d 0 -" % T,
     "visible 0", "tick 0 " + DT, "tick 0 " + DT, "intensity 0 " + h(2.0), "lod 0 " + h(-1.0),
     "lod 0 " + h(0.25), "kill 0", "tick 0 " + DT, "release 0"],
    # Beyond pbubble, behind the near plane, and outside a side plane: the visibility test's
    # three exits.
    [ALE, CAM, typ(near=40.0, far=60.0), look(0, b"sparks", SPARKS),
     "pe 0 " + at(0.0, 0.0, -200.0), "start 0 %d 0 -" % T, "visible 0",
     "pe 1 " + at(0.0, 0.0, 50.0), "start 1 %d 0 -" % T, "visible 1",
     "pe 2 " + at(300.0, 0.0, -50.0), "start 2 %d 0 -" % T, "visible 2",
     "pe 3 " + at(10.0, 5.0, -50.0), "start 3 %d 0 -" % T, "visible 3"],
    # The look: the generic one under a level above the priority and within the generic one;
    # a missing effect is reported and the effect killed; no look at all fails the start.
    [ALE, CAM, typ(prio=0.5, gprio=1.5), look(0, b"missing", MISSING), look(1, b"sparks", SPARKS),
     "pe 0 " + BEHIND, "start 0 %d 0 1" % T, "pe 1 " + BEHIND, "start 1 %d 0 -" % T,
     "pe 2 " + BEHIND, "start 2 %d - -" % T, "release 0", "release 1", "release 2"]
    + walks(2),
    # A start without the particles' type keeps the effect's own type when it has one: the
    # second start of an effect keeps the type the first gave it.
    [ALE, CAM, typ(), typ(t=7, prio=0.25), look(0, b"sparks", SPARKS), "pe 0 " + BEHIND,
     "start 0 %d 0 -" % T, "start 0 7 0 -", "release 0"] + walks(2),
]


def main():
    lines = ["# P5.6 space particle effect oracle inputs, written by make_particle_effect_fixtures.py."]
    lines += [" ; ".join(case) for case in CASES]
    with open(os.path.join(HERE, "particle_effect.list"), "w", newline="\n") as out:
        out.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
