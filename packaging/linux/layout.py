"""Set Finder's icon view and arrange the four visible items on the disk image."""
from pathlib import Path
import sys

from ds_store import DSStore

with DSStore.open(str(Path(sys.argv[1]) / ".DS_Store"), "w+") as ds:
    ds["."]["bwsp"] = {
        "ShowStatusBar": False, "ShowPathbar": False, "ShowSidebar": False,
        "ShowTabView": False, "ShowToolbar": False, "ContainerShowSidebar": False,
        "SidebarWidth": 0, "WindowBounds": "{{280, 220}, {540, 338}}",
    }
    ds["."]["icvp"] = {
        "viewOptionsVersion": 1, "backgroundType": 0,
        "gridOffsetX": 0.0, "gridOffsetY": 0.0, "gridSpacing": 100.0,
        "arrangeBy": "none", "showIconPreview": True, "iconSize": 88.0,
        "textSize": 13.0, "labelOnBottom": True, "showItemInfo": False,
    }
    ds["."]["vSrn"] = ("long", 1)
    ds["."]["vstl"] = ("type", b"icnv")
    for name, x, y in [
        ("Snaploom.app", 130, 84), ("Applications", 400, 84),
        ("安装说明.txt", 130, 238), ("开源许可.txt", 400, 238),
    ]:
        ds[name]["Iloc"] = (x, y)
