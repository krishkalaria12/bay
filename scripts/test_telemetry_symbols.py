"""Run with python3 -I scripts/test_telemetry_symbols.py on a release Mac."""
import json
from pathlib import Path
import runpy
import sqlite3
import sys
import tempfile
import unittest
import uuid


ROOT = Path(__file__).resolve().parents[1]
symbols = runpy.run_path(str(ROOT / 'scripts/telemetry-symbols.py'))


class SymbolTests(unittest.TestCase):
    def test_only_unresolved_production_frames(self):
        db = sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.executescript((ROOT / "apps/telemetry/migrations/0001_events.sql").read_text())
        image = str(uuid.uuid4()).upper()
        for event, prop, environment, offset in [
            ("$exception", "frames", "production", 42),
            ("app_freeze", "samples", "production", 42),
            ("$exception", "frames", "selftest", 70),
            ("app_freeze", "frames", "production", 88),
        ]:
            frames = json.dumps([{"image_uuid": image.lower(), "offset": offset}])
            db.execute("""INSERT INTO events(uuid,day,ts,event,source,env,ingest,props)
                       VALUES (?,date('now'),123,?,'bay-desktop',?,'key',?)""",
                       (str(uuid.uuid4()), event, environment, json.dumps({prop: frames})))
        db.execute("INSERT INTO frame_symbols VALUES(?,88,'known')", (image,))
        self.assertEqual(db.execute(symbols["PENDING"]).fetchall(), [(image, 42)])

    @unittest.skipUnless(sys.platform == "darwin", "requires Xcode tools")
    def test_real_dsym_matches_uuid_and_image_offset(self):
        run = symbols["run"]
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            source = folder / "test.c"
            source.write_text("int render(){return 7;}\nint main(){return render();}\n")
            run("clang", "-arch", "arm64", "-g", "-O0", source, "-o", folder / "test")
            binary = folder / "test.dSYM/Contents/Resources/DWARF/test"
            image = run("dwarfdump", "--uuid", binary).split()[1]
            table = run("nm", folder / "test").splitlines()
            location = int(next(line.split()[0] for line in table if line.endswith(" _render")), 16)
            offset = location - symbols["BASE"]
            self.assertEqual(list(symbols["resolve"](binary, image, [offset])), [(image, offset, "render")])
            with self.assertRaisesRegex(ValueError, "different image"):
                list(symbols["resolve"](binary, str(uuid.uuid4()).upper(), [offset]))


if __name__ == "__main__":
    unittest.main()
