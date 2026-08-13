from typing import cast
import os

os.add_dll_directory(os.path.expanduser("~"))
os.add_dll_directory(os.path.join(os.environ.get("SystemRoot", "C:\\Windows"), "System32"))

import usb  # noqa: E402

print("usb.__version__:", usb.__version__)

import usb.core  # noqa: E402

print("usb.core imported OK")

try:
    dev = cast(usb.core.Device, usb.core.find(idVendor=0x0548, idProduct=0x1005))
    print("found:", dev)
except usb.core.NoBackendError as e:
    print("NoBackendError:", e)
except Exception as e:
    print("other error:", e)
