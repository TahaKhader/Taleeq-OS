#!/usr/bin/env python3
"""Build a bootable Taleeq UEFI ISO9660 image with El Torito.

The ISO contains the ESP tree twice:
  * as ISO9660 files (for firmware that mounts the CD filesystem directly)
  * as an 8 MiB FAT16 El Torito no-emulation boot image (the UEFI path)

No mkisofs, genisoimage, xorriso or third-party ISO library is used.

Usage:
  python tools/mkiso/mkiso.py --esp build/esp --out build/taleeq.iso
"""

from __future__ import annotations

import argparse
import math
import struct
import time
from dataclasses import dataclass, field
from pathlib import Path

SECTOR = 512
BLOCK = 2048
# Align the hybrid EFI partition to 1 MiB (512 ISO blocks) for firmware/tools.
HYBRID_ALIGN_BLOCKS = 512

# --- FAT16 boot image -------------------------------------------------------

FAT_RESERVED_SECTORS = 1
FAT_COPIES = 2
FAT_ROOT_ENTRIES = 512
FAT_MEDIA = 0xF8
FAT_EOC = 0xFFFF
DIR_ATTRIBUTE = 0x10
FILE_ATTRIBUTE = 0x20


@dataclass
class Node:
    name: str
    is_dir: bool
    children: list["Node"] = field(default_factory=list)
    data: bytes = b""
    cluster: int = 0
    clusters: list[int] = field(default_factory=list)
    size: int = 0
    lba: int = 0
    parent: "Node | None" = None
    number: int = 0


def build_tree(source: Path) -> Node:
    def visit(path: Path) -> Node:
        node = Node(name=path.name.upper(), is_dir=path.is_dir())
        if path.is_dir():
            for child in sorted(path.iterdir(), key=lambda item: item.name.upper()):
                child_node = visit(child)
                child_node.parent = node
                node.children.append(child_node)
        else:
            node.data = path.read_bytes()
            node.size = len(node.data)
        return node

    root = visit(source)
    root.name = ""
    return root


def fat_short_name(name: str) -> bytes:
    upper = name.upper()
    if "." in upper:
        stem, extension = upper.rsplit(".", 1)
    else:
        stem, extension = upper, ""
    if len(stem) > 8 or len(extension) > 3:
        raise ValueError(f"FAT 8.3 name required: {name}")
    return stem.ljust(8).encode("ascii") + extension.ljust(3).encode("ascii")


def fat_date_time() -> tuple[int, int]:
    now = time.localtime()
    year = max(1980, min(2107, now.tm_year))
    date = ((year - 1980) << 9) | (now.tm_mon << 5) | now.tm_mday
    clock = (now.tm_hour << 11) | (now.tm_min << 5) | (now.tm_sec // 2)
    return date, clock


def fat_directory_entry(
    name: str, attributes: int, cluster: int, size: int, date: int, clock: int
) -> bytes:
    entry = bytearray(32)
    if name == ".":
        entry[0:11] = b"." + b" " * 10
    elif name == "..":
        entry[0:11] = b".." + b" " * 9
    else:
        entry[0:11] = fat_short_name(name)
    entry[11] = attributes
    struct.pack_into("<H", entry, 18, date)
    struct.pack_into("<H", entry, 22, clock)
    struct.pack_into("<H", entry, 24, date)
    struct.pack_into("<H", entry, 20, (cluster >> 16) & 0xFFFF)
    struct.pack_into("<H", entry, 26, cluster & 0xFFFF)
    struct.pack_into("<I", entry, 28, size)
    return bytes(entry)


def fat_directory_size(node: Node) -> int:
    count = 2 if node.parent is not None else 0
    count += len(node.children)
    return count * 32


class Fat16Image:
    """Minimal FAT16 superfloppy used as the El Torito UEFI boot image."""

    def __init__(self, size_bytes: int) -> None:
        if size_bytes % SECTOR:
            raise ValueError("FAT image size must be a multiple of 512 bytes")
        self.total_sectors = size_bytes // SECTOR
        self.sectors_per_cluster = 1
        self.root_dir_sectors = FAT_ROOT_ENTRIES * 32 // SECTOR

        while True:
            self.fat_sectors = self._calculate_fat_sectors()
            data_sectors = (
                self.total_sectors
                - FAT_RESERVED_SECTORS
                - FAT_COPIES * self.fat_sectors
                - self.root_dir_sectors
            )
            self.cluster_count = data_sectors // self.sectors_per_cluster
            if 4085 <= self.cluster_count <= 65524:
                break
            if self.cluster_count > 65524:
                self.sectors_per_cluster *= 2
                continue
            raise ValueError(
                "FAT16 boot image is too small; use at least 4 MiB"
            )

        self.cluster_bytes = self.sectors_per_cluster * SECTOR
        self.root_start = (
            FAT_RESERVED_SECTORS + FAT_COPIES * self.fat_sectors
        ) * SECTOR
        self.data_start = self.root_start + self.root_dir_sectors * SECTOR
        self.image = bytearray(size_bytes)
        self.fat = [0] * (self.cluster_count + 2)
        self.fat[0] = FAT_MEDIA
        self.fat[1] = FAT_EOC
        self.next_cluster = 2

    def _calculate_fat_sectors(self) -> int:
        fat_sectors = 1
        while True:
            data_sectors = (
                self.total_sectors
                - FAT_RESERVED_SECTORS
                - FAT_COPIES * fat_sectors
                - self.root_dir_sectors
            )
            clusters = data_sectors // self.sectors_per_cluster
            needed = math.ceil((clusters + 2) * 2 / SECTOR)
            if needed <= fat_sectors:
                return fat_sectors
            fat_sectors = needed

    def allocate(self, count: int) -> list[int]:
        if count <= 0:
            return []
        first = self.next_cluster
        if first + count > len(self.fat):
            raise RuntimeError("FAT16 boot image is full")
        clusters = list(range(first, first + count))
        for index, cluster in enumerate(clusters):
            self.fat[cluster] = (
                cluster + 1 if index + 1 < len(clusters) else FAT_EOC
            )
        self.next_cluster += count
        return clusters

    def write_chain(self, clusters: list[int], data: bytes) -> None:
        for index, cluster in enumerate(clusters):
            start = self.data_start + (cluster - 2) * self.cluster_bytes
            chunk = data[index * self.cluster_bytes : (index + 1) * self.cluster_bytes]
            self.image[start : start + len(chunk)] = chunk

    def assign(self, node: Node) -> None:
        if node.is_dir:
            # FAT16 has a fixed root directory and no root cluster.
            if node.parent is not None:
                count = max(
                    1, math.ceil(fat_directory_size(node) / self.cluster_bytes)
                )
                node.clusters = self.allocate(count)
                node.cluster = node.clusters[0]
            for child in node.children:
                self.assign(child)
            return

        count = max(1, math.ceil(node.size / self.cluster_bytes))
        node.clusters = self.allocate(count)
        node.cluster = node.clusters[0]
        self.write_chain(node.clusters, node.data)

    def write_directory(self, node: Node) -> None:
        date, clock = fat_date_time()
        entries = bytearray()
        if node.parent is not None:
            entries += fat_directory_entry(
                ".", DIR_ATTRIBUTE, node.cluster, 0, date, clock
            )
            entries += fat_directory_entry(
                "..", DIR_ATTRIBUTE, node.parent.cluster, 0, date, clock
            )
        for child in node.children:
            attributes = DIR_ATTRIBUTE if child.is_dir else FILE_ATTRIBUTE
            entries += fat_directory_entry(
                child.name,
                attributes,
                child.cluster,
                0 if child.is_dir else child.size,
                date,
                clock,
            )
        if len(entries) > len(node.clusters) * self.cluster_bytes:
            raise RuntimeError(f"FAT directory overflow: {node.name}")
        self.write_chain(node.clusters, bytes(entries))

    def write_directories(self, node: Node) -> None:
        self.write_directory(node)
        for child in node.children:
            if child.is_dir:
                self.write_directories(child)

    def write_root_directory(self, root: Node) -> None:
        date, clock = fat_date_time()
        entries = bytearray()
        for child in root.children:
            attributes = DIR_ATTRIBUTE if child.is_dir else FILE_ATTRIBUTE
            entries += fat_directory_entry(
                child.name,
                attributes,
                child.cluster,
                0 if child.is_dir else child.size,
                date,
                clock,
            )
        if len(entries) > self.root_dir_sectors * SECTOR:
            raise RuntimeError("FAT16 root directory is full")
        self.image[self.root_start : self.root_start + len(entries)] = entries

    def write_boot_sector(self) -> None:
        boot = bytearray(SECTOR)
        boot[0:3] = b"\xEB\x3C\x90"
        boot[3:11] = b"TALEEQ  "
        struct.pack_into("<H", boot, 11, SECTOR)
        boot[13] = self.sectors_per_cluster
        struct.pack_into("<H", boot, 14, FAT_RESERVED_SECTORS)
        boot[16] = FAT_COPIES
        struct.pack_into("<H", boot, 17, FAT_ROOT_ENTRIES)
        if self.total_sectors < 65536:
            struct.pack_into("<H", boot, 19, self.total_sectors)
        else:
            struct.pack_into("<I", boot, 32, self.total_sectors)
        boot[21] = FAT_MEDIA
        struct.pack_into("<H", boot, 22, self.fat_sectors)
        struct.pack_into("<H", boot, 24, 63)
        struct.pack_into("<H", boot, 26, 255)
        struct.pack_into("<I", boot, 28, 0)
        boot[36] = 0x80
        boot[38] = 0x29
        struct.pack_into("<I", boot, 39, 0x54414C51)
        boot[43:54] = b"TALEEQ ESP "
        boot[54:62] = b"FAT16   "
        boot[510:512] = b"\x55\xAA"
        self.image[0:SECTOR] = boot

    def write_fats(self) -> None:
        fat_bytes = bytearray(len(self.fat) * 2)
        for index, value in enumerate(self.fat):
            struct.pack_into("<H", fat_bytes, index * 2, value)
        for copy in range(FAT_COPIES):
            start = (FAT_RESERVED_SECTORS + copy * self.fat_sectors) * SECTOR
            self.image[start : start + len(fat_bytes)] = fat_bytes

    def finish(self, root: Node) -> bytes:
        self.assign(root)
        self.write_root_directory(root)
        for child in root.children:
            if child.is_dir:
                self.write_directories(child)
        self.write_fats()
        self.write_boot_sector()
        return bytes(self.image)


# --- ISO9660 ----------------------------------------------------------------

def both16(value: int) -> bytes:
    return struct.pack("<H", value) + struct.pack(">H", value)


def both32(value: int) -> bytes:
    return struct.pack("<I", value) + struct.pack(">I", value)


def iso_date() -> bytes:
    now = time.gmtime()
    return bytes(
        [
            max(0, min(255, now.tm_year - 1900)),
            now.tm_mon,
            now.tm_mday,
            now.tm_hour,
            now.tm_min,
            now.tm_sec,
            0,
        ]
    )


def pvd_date() -> bytes:
    now = time.gmtime()
    text = (
        f"{now.tm_year:04d}{now.tm_mon:02d}{now.tm_mday:02d}"
        f"{now.tm_hour:02d}{now.tm_min:02d}{now.tm_sec:02d}00"
    )
    return text.encode("ascii") + b"\x00"


def iso_identifier(node: Node) -> bytes:
    if node.is_dir:
        return node.name.upper().encode("ascii")
    return (node.name.upper() + ";1").encode("ascii")


def dirent_length(name: bytes) -> int:
    # 33 fixed bytes are followed by the name; records must end on a word boundary.
    length = 33 + len(name)
    return length + (length & 1)


def directory_record(
    name: bytes, extent: int, size: int, flags: int
) -> bytes:
    length = dirent_length(name)
    record = bytearray(length)
    record[0] = length
    record[1] = 0
    record[2:10] = both32(extent)
    record[10:18] = both32(size)
    record[18:25] = iso_date()
    record[25] = flags
    record[26] = 0
    record[27] = 0
    record[28:32] = both16(1)
    record[32] = len(name)
    record[33 : 33 + len(name)] = name
    return bytes(record)


def collect_directories(root: Node) -> list[Node]:
    directories: list[Node] = []
    queue = [root]
    while queue:
        node = queue.pop(0)
        node.number = len(directories) + 1
        directories.append(node)
        queue.extend(child for child in node.children if child.is_dir)
    return directories


def collect_files(root: Node) -> list[Node]:
    files: list[Node] = []
    queue = [root]
    while queue:
        node = queue.pop(0)
        for child in node.children:
            if child.is_dir:
                queue.append(child)
            else:
                files.append(child)
    return files


def directory_data_size(node: Node) -> int:
    total = dirent_length(b"\x00") + dirent_length(b"\x01")
    total += sum(dirent_length(iso_identifier(child)) for child in node.children)
    return math.ceil(total / BLOCK) * BLOCK


def path_record(name: bytes, extent: int, parent: int, big_endian: bool) -> bytes:
    length = 8 + len(name)
    if length & 1:
        length += 1
    record = bytearray(length)
    record[0] = len(name)
    record[1] = 0
    order = ">" if big_endian else "<"
    struct.pack_into(order + "I", record, 2, extent)
    struct.pack_into(order + "H", record, 6, parent)
    record[8 : 8 + len(name)] = name
    return bytes(record)


def path_table(directories: list[Node], big_endian: bool) -> bytes:
    output = bytearray()
    for node in directories:
        name = b"\x00" if node.parent is None else node.name.encode("ascii")
        parent = 1 if node.parent is None else node.parent.number
        output += path_record(name, node.lba, parent, big_endian)
    return bytes(output)


def parse_directory_record(data: bytes, offset: int):
    length = data[offset]
    if length < 34:
        raise RuntimeError(f"invalid ISO directory record length {length}")
    extent = struct.unpack_from("<I", data, offset + 2)[0]
    size = struct.unpack_from("<I", data, offset + 10)[0]
    flags = data[offset + 25]
    name_length = data[offset + 32]
    name = bytes(data[offset + 33 : offset + 33 + name_length])
    return length, extent, size, flags, name


def read_iso_directory(iso: bytes, extent: int, size: int):
    data = iso[extent * BLOCK : extent * BLOCK + size]
    entries = []
    offset = 0
    while offset < len(data) and data[offset]:
        record = parse_directory_record(data, offset)
        entries.append(record)
        offset += record[0]
    return entries


def verify_iso_tree(
    iso: bytes, extent: int, size: int, source: Node, path: str = ""
) -> None:
    by_name = {
        record[4]: record
        for record in read_iso_directory(iso, extent, size)
        if record[4] not in (b"\x00", b"\x01")
    }
    for child in source.children:
        wanted = (
            child.name.upper().encode("ascii")
            if child.is_dir
            else iso_identifier(child)
        )
        record = by_name.get(wanted)
        if record is None:
            raise RuntimeError(f"ISO verification: missing {path}/{wanted.decode()}")
        _, child_extent, child_size, flags, _ = record
        if child_size != child.size:
            raise RuntimeError(f"ISO verification: size mismatch for {path}/{wanted.decode()}")
        if child.is_dir:
            if not flags & 2:
                raise RuntimeError(f"ISO verification: {path}/{wanted.decode()} is not a directory")
            verify_iso_tree(iso, child_extent, child_size, child, f"{path}/{wanted.decode()}")
        else:
            data = iso[child_extent * BLOCK : child_extent * BLOCK + child_size]
            if data != child.data:
                raise RuntimeError(f"ISO verification: data mismatch for {path}/{wanted.decode()}")


def verify_iso(iso: bytes, root: Node, boot_image: bytes, boot_lba: int) -> None:
    if len(iso) % BLOCK or len(iso) < 20 * BLOCK:
        raise RuntimeError("ISO verification: invalid image size")

    pvd = iso[16 * BLOCK : 17 * BLOCK]
    if pvd[0] != 1 or pvd[1:6] != b"CD001" or pvd[6] != 1:
        raise RuntimeError("ISO verification: missing primary volume descriptor")
    if struct.unpack_from("<I", pvd, 80)[0] != len(iso) // BLOCK:
        raise RuntimeError("ISO verification: volume size mismatch")
    if (
        struct.unpack_from("<H", pvd, 120)[0] != 1
        or struct.unpack_from("<H", pvd, 124)[0] != 1
        or struct.unpack_from("<H", pvd, 128)[0] != BLOCK
    ):
        raise RuntimeError("ISO verification: invalid volume metadata")
    if pvd[881] != 1:
        raise RuntimeError("ISO verification: invalid file structure version")

    path_size = struct.unpack_from("<I", pvd, 132)[0]
    for offset, order in ((140, "<"), (148, ">")):
        table_lba = struct.unpack_from(order + "I", pvd, offset)[0]
        table = iso[table_lba * BLOCK : table_lba * BLOCK + path_size]
        if len(table) != path_size:
            raise RuntimeError("ISO verification: truncated path table")
        position = 0
        first = True
        while position < path_size:
            name_length = table[position]
            record_length = 8 + name_length
            record_length += record_length & 1
            if name_length == 0 or position + record_length > path_size:
                raise RuntimeError("ISO verification: invalid path table record")
            extent = struct.unpack_from(order + "I", table, position + 2)[0]
            parent = struct.unpack_from(order + "H", table, position + 6)[0]
            name = table[position + 8 : position + 8 + name_length]
            if first:
                if name != b"\x00" or extent != root.lba or parent != 1:
                    raise RuntimeError("ISO verification: invalid root path record")
                first = False
            elif parent < 1:
                raise RuntimeError("ISO verification: invalid path table parent")
            position += record_length
        if first or position != path_size:
            raise RuntimeError("ISO verification: invalid path table size")

    root_length, root_extent, root_size, root_flags, root_name = parse_directory_record(
        pvd, 156
    )
    if root_length != 34 or root_name != b"\x00" or not root_flags & 2:
        raise RuntimeError("ISO verification: invalid root directory record")
    if root_extent != root.lba or root_size != root.size:
        raise RuntimeError("ISO verification: root extent mismatch")
    verify_iso_tree(iso, root_extent, root_size, root)

    boot_record = iso[17 * BLOCK : 18 * BLOCK]
    if boot_record[0] != 0 or boot_record[1:6] != b"CD001":
        raise RuntimeError("ISO verification: missing El Torito boot record")
    catalog_lba = struct.unpack_from("<I", boot_record, 71)[0]
    catalog = iso[catalog_lba * BLOCK : (catalog_lba + 1) * BLOCK]
    validation = catalog[0:32]
    if validation[0] != 1 or validation[1] != 0xEF:
        raise RuntimeError("ISO verification: invalid El Torito validation entry")
    if sum(struct.unpack("<16H", validation)) & 0xFFFF:
        raise RuntimeError("ISO verification: invalid El Torito checksum")
    entry = catalog[32:64]
    sector_count = struct.unpack_from("<H", entry, 6)[0]
    load_lba = struct.unpack_from("<I", entry, 8)[0]
    if entry[0] != 0x88 or entry[1] != 0:
        raise RuntimeError("ISO verification: invalid El Torito boot entry")
    if load_lba != boot_lba or sector_count * 512 != len(boot_image):
        raise RuntimeError("ISO verification: El Torito boot image mismatch")
    if iso[load_lba * BLOCK : load_lba * BLOCK + len(boot_image)] != boot_image:
        raise RuntimeError("ISO verification: embedded boot image mismatch")
    if boot_image[510:512] != b"\x55\xAA":
        raise RuntimeError("ISO verification: invalid FAT16 boot sector")

    mbr = iso[0:SECTOR]
    if mbr[510:512] != b"\x55\xAA":
        raise RuntimeError("ISO verification: invalid hybrid MBR signature")
    partition = mbr[446:462]
    if partition[0] != 0x80 or partition[4] != 0xEF:
        raise RuntimeError("ISO verification: invalid hybrid EFI partition")
    partition_start = struct.unpack_from("<I", partition, 8)[0]
    partition_sectors = struct.unpack_from("<I", partition, 12)[0]
    if (
        partition_start != boot_lba * (BLOCK // SECTOR)
        or partition_sectors * SECTOR != len(boot_image)
    ):
        raise RuntimeError("ISO verification: hybrid partition mismatch")
    if (partition_start + partition_sectors) * SECTOR > len(iso):
        raise RuntimeError("ISO verification: hybrid partition out of bounds")


def make_hybrid_mbr(partition_start: int, partition_sectors: int) -> bytes:
    """MBR that exposes the El Torito FAT image as an EFI System Partition.

    UEFI optical boot uses El Torito. UEFI USB boot uses this partition table,
    so the same image works after a raw write to a stick. Legacy BIOS lands on
    a small stub that says UEFI is required instead of silently failing.
    """
    code = bytes(
        [
            0xFA,  # cli
            0x31, 0xC0,  # xor ax, ax
            0x8E, 0xD8,  # mov ds, ax
            0x8E, 0xC0,  # mov es, ax
            0x8E, 0xD0,  # mov ss, ax
            0xBC, 0x00, 0x7C,  # mov sp, 0x7C00
            0xFB,  # sti
            0xBE, 0x21, 0x00,  # mov si, message (offset 33)
            0xAC,  # lodsb
            0x84, 0xC0,  # test al, al
            0x74, 0x09,  # jz halt
            0xB4, 0x0E,  # mov ah, 0x0E
            0xBB, 0x07, 0x00,  # mov bx, 0x0007
            0xCD, 0x10,  # int 0x10
            0xEB, 0xF2,  # jmp lodsb
            0xF4,  # halt: hlt
            0xEB, 0xFD,  # jmp halt
        ]
    )
    message = b"Taleeq OS: UEFI boot required.\r\n\x00"
    mbr = bytearray(512)
    mbr[0 : len(code)] = code
    mbr[len(code) : len(code) + len(message)] = message
    struct.pack_into("<I", mbr, 440, 0x54414C51)  # disk signature
    entry = 446
    mbr[entry] = 0x80  # active
    mbr[entry + 1 : entry + 4] = b"\xFE\xFF\xFF"  # CHS start (ignored)
    mbr[entry + 4] = 0xEF  # EFI System Partition
    mbr[entry + 5 : entry + 8] = b"\xFE\xFF\xFF"  # CHS end (ignored)
    struct.pack_into("<I", mbr, entry + 8, partition_start)
    struct.pack_into("<I", mbr, entry + 12, partition_sectors)
    mbr[510:512] = b"\x55\xAA"
    return bytes(mbr)


def build_iso(root: Node, boot_image: bytes) -> bytes:
    directories = collect_directories(root)
    files = collect_files(root)

    for node in directories:
        node.size = directory_data_size(node)

    path_l_size = sum(
        8 + len(b"\x00" if node.parent is None else node.name.encode("ascii"))
        + (
            8
            + len(b"\x00" if node.parent is None else node.name.encode("ascii"))
        ) % 2
        for node in directories
    )
    path_l_blocks = math.ceil(path_l_size / BLOCK)

    cursor = 20  # 0-15 system area, 16 PVD, 17 boot record, 18 terminator, 19 catalog
    path_l_lba = cursor
    cursor += path_l_blocks
    path_m_lba = cursor
    cursor += path_l_blocks

    for node in directories:
        node.lba = cursor
        cursor += node.size // BLOCK

    for node in files:
        node.lba = cursor
        cursor += max(1, math.ceil(node.size / BLOCK))

    boot_lba = (cursor + HYBRID_ALIGN_BLOCKS - 1) & ~(HYBRID_ALIGN_BLOCKS - 1)
    boot_blocks = math.ceil(len(boot_image) / BLOCK)
    total_blocks = boot_lba + boot_blocks

    iso = bytearray(total_blocks * BLOCK)

    # Primary Volume Descriptor.
    pvd = bytearray(BLOCK)
    pvd[0] = 1
    pvd[1:6] = b"CD001"
    pvd[6] = 1
    pvd[8:40] = b"TALEEQ OS".ljust(32)
    pvd[40:72] = b"TALEEQ_OS".ljust(32)
    pvd[80:88] = both32(total_blocks)
    pvd[120:124] = both16(1)  # volume set size
    pvd[124:128] = both16(1)  # volume sequence number
    pvd[128:132] = both16(BLOCK)  # logical block size
    pvd[132:140] = both32(path_l_size)
    struct.pack_into("<I", pvd, 140, path_l_lba)
    struct.pack_into("<I", pvd, 144, 0)
    struct.pack_into(">I", pvd, 148, path_m_lba)
    struct.pack_into(">I", pvd, 152, 0)
    pvd[156:190] = directory_record(b"\x00", root.lba, root.size, 2)
    pvd[190:318] = b"TALEEQ".ljust(128)
    pvd[318:446] = b"TALEEQ OS".ljust(128)
    pvd[446:574] = b"TALEEQ OS BUILD".ljust(128)
    pvd[574:702] = b"TALEEQ OS".ljust(128)
    pvd[813:830] = pvd_date()
    pvd[830:847] = pvd_date()
    pvd[847:864] = b"\x00" * 17  # expiration date: not specified
    pvd[864:881] = pvd_date()
    pvd[881] = 1
    iso[16 * BLOCK : 17 * BLOCK] = pvd

    # El Torito boot record.
    boot_record = bytearray(BLOCK)
    boot_record[0] = 0
    boot_record[1:6] = b"CD001"
    boot_record[6] = 1
    boot_record[7:39] = b"EL TORITO SPECIFICATION".ljust(32)
    struct.pack_into("<I", boot_record, 71, 19)
    iso[17 * BLOCK : 18 * BLOCK] = boot_record

    # Volume descriptor set terminator.
    terminator = bytearray(BLOCK)
    terminator[0] = 255
    terminator[1:6] = b"CD001"
    terminator[6] = 1
    iso[18 * BLOCK : 19 * BLOCK] = terminator

    # El Torito boot catalog.
    catalog = bytearray(BLOCK)
    validation = bytearray(32)
    validation[0] = 1
    validation[1] = 0xEF  # UEFI system
    validation[4:28] = b"TALEEQ UEFI BOOT".ljust(24)
    validation[30] = 0x55
    validation[31] = 0xAA
    struct.pack_into("<H", validation, 28, 0)
    words = struct.unpack("<16H", bytes(validation))
    checksum = (-sum(words)) & 0xFFFF
    struct.pack_into("<H", validation, 28, checksum)
    catalog[0:32] = validation

    entry = bytearray(32)
    entry[0] = 0x88  # bootable
    entry[1] = 0  # no emulation
    struct.pack_into("<H", entry, 6, len(boot_image) // SECTOR)
    struct.pack_into("<I", entry, 8, boot_lba)
    catalog[32:64] = entry
    iso[19 * BLOCK : 20 * BLOCK] = catalog

    # Path tables.
    l_table = path_table(directories, big_endian=False)
    m_table = path_table(directories, big_endian=True)
    iso[path_l_lba * BLOCK : path_l_lba * BLOCK + len(l_table)] = l_table
    iso[path_m_lba * BLOCK : path_m_lba * BLOCK + len(m_table)] = m_table

    # Directory extents.
    for node in directories:
        size = node.size
        name = b"\x00"
        parent = node.lba if node.parent is None else node.parent.lba
        records = [
            directory_record(name, node.lba, size, 2),
            directory_record(b"\x01", parent, size, 2),
        ]
        for child in node.children:
            identifier = iso_identifier(child)
            records.append(
                directory_record(
                    identifier,
                    child.lba,
                    child.size,
                    2 if child.is_dir else 0,
                )
            )
        data = b"".join(records)
        if len(data) > size:
            raise RuntimeError(f"ISO directory overflow: {node.name}")
        start = node.lba * BLOCK
        iso[start : start + size] = data.ljust(size, b"\x00")

    # File extents.
    for node in files:
        start = node.lba * BLOCK
        iso[start : start + node.size] = node.data

    # El Torito FAT16 boot image.
    iso[boot_lba * BLOCK : boot_lba * BLOCK + len(boot_image)] = boot_image

    # Hybrid MBR: the same FAT image is a 1 MiB-aligned EFI System Partition.
    iso[0:SECTOR] = make_hybrid_mbr(
        boot_lba * (BLOCK // SECTOR), len(boot_image) // SECTOR
    )

    image = bytes(iso)
    verify_iso(image, root, boot_image, boot_lba)
    return image


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--esp", type=Path, required=True, help="ESP source directory")
    parser.add_argument("--out", type=Path, required=True, help="output ISO image")
    parser.add_argument(
        "--fat-out", type=Path, help="optionally save the El Torito FAT16 image"
    )
    parser.add_argument("--fat-size-mb", type=int, default=8)
    args = parser.parse_args()

    if not args.esp.is_dir():
        raise SystemExit(f"ESP directory not found: {args.esp}")

    tree = build_tree(args.esp)
    fat = Fat16Image(args.fat_size_mb * 1024 * 1024)
    boot_image = fat.finish(tree)
    if args.fat_out:
        args.fat_out.parent.mkdir(parents=True, exist_ok=True)
        args.fat_out.write_bytes(boot_image)

    iso = build_iso(tree, boot_image)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_bytes(iso)
    print(
        f"wrote {args.out} ({len(iso) // (1024 * 1024)} MiB ISO9660, "
        f"{args.fat_size_mb} MiB FAT16 EFI boot image)"
    )


if __name__ == "__main__":
    main()
