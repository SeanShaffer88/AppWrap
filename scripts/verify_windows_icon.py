"""Read icon resources as data; never launch a Windows executable."""

from __future__ import annotations

import ctypes as ct
import struct
from pathlib import Path

REQUIRED = {(16, 16), (32, 32)}


def ico_frames(data: bytes) -> dict[tuple[int, int], bytes]:
    reserved, kind, count = struct.unpack_from("<HHH", data)
    if (reserved, kind) != (0, 1) or count > 256:
        raise ValueError("invalid ICO header")
    frames = {}
    for index in range(count):
        width, height, _, _, _, _, size, start = struct.unpack_from(
            "<BBBBHHII", data, 6 + index * 16
        )
        if not size or start < 6 + count * 16 or start + size > len(data):
            raise ValueError("invalid ICO frame bounds")
        dimensions = (width or 256, height or 256)
        frames[dimensions] = data[start : start + size]
    return frames


def require_embedded_icon(exe: Path, icon: Path) -> None:
    """Require one RT_GROUP_ICON with the exact source artwork at 16 and 32 px."""
    expected = ico_frames(icon.read_bytes())
    if not REQUIRED <= expected.keys():
        raise RuntimeError(f"missing small icon frames: {icon}")

    kernel = ct.WinDLL("kernel32", use_last_error=True)
    ptr, dword = ct.c_void_p, ct.c_ulong
    callback_type = ct.WINFUNCTYPE(ct.c_int, ptr, ptr, ptr, ct.c_ssize_t)
    signatures = {
        "LoadLibraryExW": ([ct.c_wchar_p, ptr, dword], ptr),
        "FreeLibrary": ([ptr], ct.c_int),
        "EnumResourceNamesW": ([ptr, ptr, callback_type, ct.c_ssize_t], ct.c_int),
        "FindResourceW": ([ptr, ptr, ptr], ptr),
        "SizeofResource": ([ptr, ptr], dword),
        "LoadResource": ([ptr, ptr], ptr),
        "LockResource": ([ptr], ptr),
    }
    for name, (args, result) in signatures.items():
        method = getattr(kernel, name)
        method.argtypes = args
        method.restype = result
    # LOAD_LIBRARY_AS_IMAGE_RESOURCE | LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE.
    module = kernel.LoadLibraryExW(str(exe.resolve()), None, 0x60)
    if not module:
        raise ct.WinError(ct.get_last_error())

    resources = []

    @callback_type
    def remember(_module, _type, name, _param):
        if name:
            resources.append(name)
        return 1

    def read_resource(name: int, kind: int) -> bytes:
        resource = kernel.FindResourceW(module, name, kind)
        size = kernel.SizeofResource(module, resource) if resource else 0
        data = kernel.LoadResource(module, resource) if size else None
        address = kernel.LockResource(data) if data else None
        if not address or size > 1024 * 1024:
            return b""
        return ct.string_at(address, size)

    try:
        kernel.EnumResourceNamesW(module, 14, remember, 0)  # RT_GROUP_ICON
        for name in resources:
            group = read_resource(name, 14)
            if len(group) < 6:
                continue
            reserved, kind, count = struct.unpack_from("<HHH", group)
            if (reserved, kind) != (0, 1) or 6 + 14 * count > len(group):
                continue
            matches = set()
            for index in range(count):
                w, h, _, _, _, _, size, resource_id = struct.unpack_from(
                    "<BBBBHHIH", group, 6 + index * 14
                )
                dims = (w or 256, h or 256)
                if dims in REQUIRED:
                    frame = read_resource(resource_id, 3)  # RT_ICON
                    if len(frame) == size and frame == expected[dims]:
                        matches.add(dims)
            if matches == REQUIRED:
                return
    finally:
        kernel.FreeLibrary(module)

    raise RuntimeError(f"the executable does not embed the reviewed small icons: {exe}")
