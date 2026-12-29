"""Read members of a 7z archive with the standard library only.

Enough of the 7z format for the Stack Exchange data dump: folders with a single LZMA,
LZMA2 or copy coder, an optionally encoded header, and solid folders split into substreams.
Anything else raises ValueError. Reference: 7-Zip's DOC/7zFormat.txt.
"""

import lzma
import struct

SIGNATURE = b"7z\xbc\xaf\x27\x1c"
CHUNK = 1 << 20

(K_END, K_HEADER, K_ARCHIVE_PROPERTIES, K_ADDITIONAL_STREAMS, K_MAIN_STREAMS, K_FILES, K_PACK_INFO,
 K_UNPACK_INFO, K_SUBSTREAMS, K_SIZE, K_CRC, K_FOLDER, K_CODERS_UNPACK_SIZE, K_NUM_UNPACK_STREAM,
 K_EMPTY_STREAM, K_EMPTY_FILE, K_ANTI, K_NAME) = range(18)
K_ENCODED_HEADER = 0x17
K_DUMMY = 0x19


class Reader:
    def __init__(self, data):
        self.data, self.pos = data, 0

    def byte(self):
        value = self.data[self.pos]
        self.pos += 1
        return value

    def take(self, count):
        if self.pos + count > len(self.data):
            raise ValueError("7z header truncated")
        value = self.data[self.pos:self.pos + count]
        self.pos += count
        return value

    def number(self):
        first, mask, value = self.byte(), 0x80, 0
        for index in range(8):
            if first & mask == 0:
                return value | ((first & (mask - 1)) << (8 * index))
            value |= self.byte() << (8 * index)
            mask >>= 1
        return value

    def bits(self, count):
        out, mask, current = [], 0, 0
        for _ in range(count):
            if mask == 0:
                current, mask = self.byte(), 0x80
            out.append(bool(current & mask))
            mask >>= 1
        return out

    def digests(self, count):
        defined = [True] * count if self.byte() else self.bits(count)
        return [struct.unpack("<I", self.take(4))[0] if d else None for d in defined]


def read_streams_info(r):
    info = {"pack_pos": 0, "pack_sizes": [], "folders": [], "substreams": None}
    while (kind := r.byte()) != K_END:
        if kind == K_PACK_INFO:
            info["pack_pos"] = r.number()
            count = r.number()
            while (sub := r.byte()) != K_END:
                if sub == K_SIZE:
                    info["pack_sizes"] = [r.number() for _ in range(count)]
                elif sub == K_CRC:
                    r.digests(count)
                else:
                    raise ValueError(f"7z pack info property {sub}")
        elif kind == K_UNPACK_INFO:
            if r.byte() != K_FOLDER:
                raise ValueError("7z unpack info without folders")
            count = r.number()
            if r.byte() != 0:
                raise ValueError("7z external folders")
            for _ in range(count):
                coders = []
                for _ in range(r.number()):
                    flags = r.byte()
                    coder = {"id": r.take(flags & 0x0F), "props": b""}
                    if flags & 0x10:
                        raise ValueError("7z complex coder")
                    if flags & 0x20:
                        coder["props"] = r.take(r.number())
                    coders.append(coder)
                if len(coders) != 1:
                    raise ValueError("7z folder with more than one coder")
                info["folders"].append({"coder": coders[0], "unpack_size": None})
            if r.byte() != K_CODERS_UNPACK_SIZE:
                raise ValueError("7z unpack sizes missing")
            for folder in info["folders"]:
                folder["unpack_size"] = r.number()
            while (sub := r.byte()) != K_END:
                if sub == K_CRC:
                    for folder, crc in zip(info["folders"], r.digests(len(info["folders"]))):
                        folder["crc_defined"] = crc is not None
                else:
                    raise ValueError(f"7z unpack info property {sub}")
        elif kind == K_SUBSTREAMS:
            counts = [1] * len(info["folders"])
            sizes = None
            while (sub := r.byte()) != K_END:
                if sub == K_NUM_UNPACK_STREAM:
                    counts = [r.number() for _ in info["folders"]]
                elif sub == K_SIZE:
                    sizes = []
                    for folder, n in zip(info["folders"], counts):
                        if n == 0:
                            continue
                        part = [r.number() for _ in range(n - 1)]
                        sizes.extend(part + [folder["unpack_size"] - sum(part)])
                elif sub == K_CRC:
                    # A folder with one stream and its own CRC lists no digest here.
                    r.digests(sum(n for f, n in zip(info["folders"], counts)
                                  if not (n == 1 and f.get("crc_defined"))))
                else:
                    raise ValueError(f"7z substreams property {sub}")
            if sizes is None:
                sizes = [f["unpack_size"] for f, n in zip(info["folders"], counts) if n == 1]
            info["substreams"] = (counts, sizes)
        else:
            raise ValueError(f"7z streams info property {kind}")
    if info["substreams"] is None:
        info["substreams"] = ([1] * len(info["folders"]), [f["unpack_size"] for f in info["folders"]])
    return info


def decompressor(coder):
    method, props = coder["id"], coder["props"]
    if method == b"\x00":
        return None
    if method == b"\x03\x01\x01":
        d = props[0]
        lc, d = d % 9, d // 9
        lp, pb = d % 5, d // 5
        flt = {"id": lzma.FILTER_LZMA1, "dict_size": struct.unpack("<I", props[1:5])[0],
               "lc": lc, "lp": lp, "pb": pb}
    elif method == b"\x21":
        bits = props[0]
        dict_size = 0xFFFFFFFF if bits == 40 else (2 | (bits & 1)) << (bits // 2 + 11)
        flt = {"id": lzma.FILTER_LZMA2, "dict_size": dict_size}
    else:
        raise ValueError(f"7z coder {method.hex()} not supported")
    return lzma.LZMADecompressor(format=lzma.FORMAT_RAW, filters=[flt])


def folder_chunks(file, offset, packed, folder):
    """Yield the folder's unpacked bytes in chunks, exactly unpack_size of them."""
    file.seek(offset)
    remaining_in, remaining_out = packed, folder["unpack_size"]
    dec = decompressor(folder["coder"])
    pending = b""
    while remaining_out > 0:
        if dec is None:
            block = file.read(min(CHUNK, remaining_in))
            if not block:
                raise ValueError("7z stream truncated")
            remaining_in -= len(block)
            out = block[:remaining_out]
        else:
            if dec.needs_input:
                pending = file.read(min(CHUNK, remaining_in)) if remaining_in else b""
                remaining_in -= len(pending)
                if not pending and dec.needs_input:
                    raise ValueError("7z stream truncated")
            else:
                pending = b""
            out = dec.decompress(pending, max_length=min(CHUNK, remaining_out))
        remaining_out -= len(out)
        yield out


def read_files_info(r):
    count = r.number()
    names, empty = [None] * count, [False] * count
    while (kind := r.byte()) != K_END:
        size = r.number()
        body = Reader(r.take(size))
        if kind == K_NAME:
            if body.byte() != 0:
                raise ValueError("7z external names")
            raw = body.data[1:].decode("utf-16-le")
            names = raw.split("\0")[:count]
        elif kind == K_EMPTY_STREAM:
            empty = body.bits(count)
    return names, empty


class Archive:
    """Open a 7z archive; members() lists names and open_member(name) yields its chunks."""

    def __init__(self, path):
        self.file = open(path, "rb")
        start = self.file.read(32)
        if start[:6] != SIGNATURE:
            raise ValueError(f"{path}: not a 7z archive")
        offset, size, _crc = struct.unpack("<QQI", start[12:32])
        self.file.seek(32 + offset)
        r = Reader(self.file.read(size))
        kind = r.byte()
        while kind == K_ENCODED_HEADER:
            info = read_streams_info(r)
            data = b"".join(self._chunks(info, 0))
            r = Reader(data)
            kind = r.byte()
        if kind != K_HEADER:
            raise ValueError("7z header missing")
        self.streams, self.names = None, []
        while (kind := r.byte()) != K_END:
            if kind == K_MAIN_STREAMS:
                self.streams = read_streams_info(r)
            elif kind == K_FILES:
                names, empty = read_files_info(r)
                self.names = [n for n, e in zip(names, empty) if not e]
            else:
                raise ValueError(f"7z header property {kind}")

    def _chunks(self, info, folder_index):
        offset = 32 + info["pack_pos"] + sum(info["pack_sizes"][:folder_index])
        yield from folder_chunks(self.file, offset, info["pack_sizes"][folder_index],
                                 info["folders"][folder_index])

    def members(self):
        return list(self.names)

    def open_member(self, name):
        """Yield the member's bytes in chunks."""
        index = self.names.index(name)
        counts, sizes = self.streams["substreams"]
        stream = 0
        for folder_index, n in enumerate(counts):
            if index < stream + n:
                skip = sum(sizes[stream:index])
                want = sizes[index]
                break
            stream += n
        else:
            raise ValueError(f"7z member {name} has no stream")
        for chunk in self._chunks(self.streams, folder_index):
            if skip >= len(chunk):
                skip -= len(chunk)
                continue
            chunk, skip = chunk[skip:], 0
            if len(chunk) >= want:
                yield chunk[:want]
                return
            want -= len(chunk)
            yield chunk
        if want:
            raise ValueError(f"7z member {name} truncated")


class ChunkFile:
    """A read-only file object over an iterator of byte chunks, for xml.etree.iterparse."""

    def __init__(self, chunks):
        self.chunks, self.buffer = iter(chunks), b""

    def read(self, size=-1):
        while size < 0 or len(self.buffer) < size:
            chunk = next(self.chunks, None)
            if chunk is None:
                break
            self.buffer += chunk
        if size < 0:
            out, self.buffer = self.buffer, b""
        else:
            out, self.buffer = self.buffer[:size], self.buffer[size:]
        return out
