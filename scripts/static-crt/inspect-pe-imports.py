"""Read the direct and delay-loaded DLL names of an exact local x64 PE image."""

import argparse
import hashlib
import json
import re
import struct
from pathlib import Path


def inspect(path):
    data = path.read_bytes()

    def get(fmt, offset):
        return struct.unpack_from('<' + fmt, data, offset)

    if data[:2] != b'MZ':
        raise ValueError('Not an MZ executable')
    pe, = get('I', 0x3c)
    if data[pe:pe + 4] != b'PE\0\0':
        raise ValueError('No PE signature')
    machine, count = get('HH', pe + 4)
    headers_size, = get('H', pe + 20)
    optional = pe + 24
    if machine != 0x8664 or get('H', optional)[0] != 0x20b or headers_size < 240:
        raise ValueError('Not an x64 PE32+ image')
    image_base, = get('Q', optional + 24)
    if get('I', optional + 108)[0] < 14:
        raise ValueError('Missing PE data directory entries')
    sections = []
    for entry in range(count):
        _, rva, size, start = get('IIII', optional + headers_size + 40 * entry + 8)
        if start + size > len(data):
            raise ValueError('Section outside the image')
        sections.append((rva, size, start))

    def file_offset(rva, length):
        for base, size, start in sections:
            if base <= rva and rva - base + length <= size:
                return start + rva - base
        raise ValueError(f'Unmapped PE address 0x{rva:x}')

    def imports(directory, fields, name_index):
        rva, size = get('II', optional + 112 + directory * 8)
        if not rva and not size:
            return []
        width = fields * 4
        if not rva or size < width or size % width != 0:
            raise ValueError('Invalid import-directory extent')
        offset = file_offset(rva, size)
        names = []
        for cursor in range(offset, offset + size, width):
            entry = get(f'{fields}I', cursor)
            if not any(entry):
                return sorted(set(names))
            name_rva = entry[name_index]
            if directory == 13 and not entry[0] & 1:
                name_rva -= image_base
            name = bytearray()
            for i in range(260):
                byte = data[file_offset(name_rva + i, 1)]
                if not byte:
                    break
                name.append(byte)
            else:
                raise ValueError('Unterminated DLL name')
            value = name.decode('ascii').lower()
            if not re.fullmatch(r'[a-z0-9_.-]+\.dll', value):
                raise ValueError(f'Unexpected DLL name: {value!r}')
            names.append(value)
        raise ValueError('Unterminated import descriptor table')

    return dict(name=path.name, bytes=len(data), architecture='x64',
                subsystem=get('H', optional + 68)[0], sha256=hashlib.sha256(data).hexdigest(),
                direct=imports(1, 5, 3), delayed=imports(13, 8, 1))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('images', type=Path, nargs='+')
    args = parser.parse_args()
    print(json.dumps([inspect(path) for path in args.images], indent=2))


if __name__ == '__main__':
    main()
