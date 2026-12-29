"""Keep the GNOME fixture pointed at the active GPUI window's published menu."""

from pathlib import Path
import sys
import time


def track_menu(log_file: Path, address_file: Path):
    published = {}
    focused_path = None
    current_address = None
    temporary_address = address_file.with_suffix(".tmp")

    with log_file.open(errors="replace") as log:
        while True:
            position = log.tell()
            line = log.readline()
            if not line.endswith("\n"):
                log.seek(position)
                time.sleep(0.05)
                continue
            if line.startswith("GPUI_MENU_FIXTURE_ADDRESS "):
                _, bus_name, path = line.split()
                published[path] = bus_name
            elif line.startswith("GPUI_MENU_FIXTURE_FOCUS "):
                _, focused_path = line.split()
            else:
                continue

            path = focused_path or next(iter(published), None)
            if path not in published:
                continue
            address = f"{published[path]} {path}\n"
            if address != current_address:
                temporary_address.write_text(address)
                temporary_address.replace(address_file)
                current_address = address


if __name__ == "__main__":
    track_menu(Path(sys.argv[1]), Path(sys.argv[2]))
