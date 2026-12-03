#!/usr/bin/env python3
"""Create a bootable Taleeq UEFI FAT32 image from an ESP directory.

Phase 2 uses a FAT32 "superfloppy" (no partition table) that OVMF boots
directly. The hybrid GPT/MBR image generator arrives with the installer phase.

Usage:
  python tools/mkimage/mkimage.py --esp build/esp --out build/taleeq-uefi.img
"""

from __future__ import annotations

import argparse
import math
import struct
import time
from dataclasses import dataclass
from pathlib import Path

SECTOR = 512
RESERVED_SECTORS = 32
NUMBER_OF_FATS = 2
FAT_EOC = 0x0FFFFFFF
FAT_MEDIA = 0x0FFFFFF8
DIR_ATTRIBUTE = 0x10
FILE_ATTRIBUTE = 0x20


@dataclass
class Node:
    path: Path
    name: str
    is_dir: bool
    children: list["Node"]
    cluster: int = 0
    size: int = 0
    data: bytes = b""


def build_tree(source: Path) -> Node:
    def visit(path: Path) -> Node:
        children = []
        if path.is_dir():
            for child in sorted(path.iterdir(), key=lambda item: item.name.upper()):
                children.append(visit(child))
        return Node(path=path, name=path.name, is_dir=path.is_dir(), children=children)

    root = visit(source)
    root.name = ""
    return root


def short_name(name: str) -> bytes:
    upper = name.upper()
    if "." in upper:
        stem, extension = upper.rsplit(".", 1)
    else:
        stem, extension = upper, ""
    if len(stem) > 8 or len(extension) > 3:
        raise ValueError(f"name is not 8.3 compatible: {name}")
    return stem.ljust(8).encode("ascii") + extension.ljust(3).encode("ascii")


def fat_date_time() -> tuple[int, int]:
    now = time.localtime()
    year = max(1980, min(2107, now.tm_year))
    date = ((year - 1980) << 9) | (now.tm_mon << 5) | now.tm_mday
    clock = (now.tm_hour << 11) | (now.tm_min << 5) | (now.tm_sec // 2)
    return date, clock


def directory_entry(name: str, attributes: int, cluster: int, size: int, date: int, clock: int) -> bytes:
    entry = bytearray(32)
    entry[0:11] = short_name(name) if name not in (".", "..") else (b"." + b" " * 10 if name == "." else b".." + b" " * 9)
    entry[11] = attributes
    struct.pack_into("<H", entry, 18, date)
    struct.pack_into("<H", entry, 22, clock)
    struct.pack_into("<H", entry, 24, date)
    struct.pack_into("<H", entry, 20, (cluster >> 16) & 0xFFFF)
    struct.pack_into("<H", entry, 26, cluster & 0xFFFF)
    struct.pack_into("<I", entry, 28, size)
    return bytes(entry)


class Fat32Image:
    def __init__(self, size_bytes: int) -> None:
        if size_bytes % SECTOR:
            raise ValueError("image size must be a multiple of 512 bytes")
        self.total_sectors = size_bytes // SECTOR
        self.sectors_per_cluster = 1
        while True:
            self.fat_sectors = self._calculate_fat_sectors()
            self.data_start_sector = RESERVED_SECTORS + NUMBER_OF_FATS * self.fat_sectors
            data_sectors = self.total_sectors - self.data_start_sector
            self.cluster_count = data_sectors // self.sectors_per_cluster
            if self.cluster_count >= 65525:
                break
            if self.sectors_per_cluster >= 128:
                raise ValueError("image is too small for FAT32; use at least 64 MiB")
            self.sectors_per_cluster *= 2
        self.cluster_bytes = self.sectors_per_cluster * SECTOR
        self.fat = [0] * (self.cluster_count + 2)
        self.fat[0] = FAT_MEDIA
        self.fat[1] = FAT_EOC
        self.next_cluster = 2
        self.image = bytearray(size_bytes)

    def _calculate_fat_sectors(self) -> int:
        fat_sectors = 1
        while True:
            data_sectors = self.total_sectors - RESERVED_SECTORS - NUMBER_OF_FATS * fat_sectors
            clusters = data_sectors // self.sectors_per_cluster
            needed = math.ceil((clusters + 2) * 4 / SECTOR)
            if needed <= fat_sectors:
                return fat_sectors
            fat_sectors = needed

    def allocate(self, count: int = 1) -> int:
        if count <= 0:
            return 0
        first = self.next_cluster
        if first + count > len(self.fat):
            raise RuntimeError("FAT32 image is full")
        for index in range(count):
            cluster = first + index
            self.fat[cluster] = cluster + 1 if index + 1 < count else FAT_EOC
        self.next_cluster += count
        return first

    def write_cluster(self, cluster: int, data: bytes, offset: int = 0) -> None:
        start = (self.data_start_sector + (cluster - 2) * self.sectors_per_cluster) * SECTOR
        end = min(start + self.cluster_bytes, start + offset + len(data))
        self.image[start + offset:end] = data[: end - (start + offset)]

    def assign(self, node: Node) -> None:
        if node.is_dir:
            node.cluster = self.allocate(1)
            for child in node.children:
                self.assign(child)
            return
        node.data = node.path.read_bytes()
        node.size = len(node.data)
        clusters = max(1, math.ceil(node.size / self.cluster_bytes))
        node.cluster = self.allocate(clusters)
        for index in range(clusters):
            start = index * self.cluster_bytes
            self.write_cluster(node.cluster + index, node.data[start:start + self.cluster_bytes])

    def write_directory(self, node: Node, parent_cluster: int) -> None:
        date, clock = fat_date_time()
        entries = bytearray()
        if node.cluster != 2:
            entries += directory_entry(".", DIR_ATTRIBUTE, node.cluster, 0, date, clock)
            entries += directory_entry("..", DIR_ATTRIBUTE, parent_cluster or 2, 0, date, clock)
        for child in node.children:
            attributes = DIR_ATTRIBUTE if child.is_dir else FILE_ATTRIBUTE
            entries += directory_entry(
                child.name,
                attributes,
                child.cluster,
                0 if child.is_dir else child.size,
                date,
                clock,
            )
        capacity = self.cluster_bytes
        if len(entries) > capacity:
            raise RuntimeError(f"directory too large for one cluster: {node.path}")
        self.write_cluster(node.cluster, bytes(entries))

    def write_directories(self, node: Node, parent_cluster: int = 0) -> None:
        self.write_directory(node, parent_cluster)
        for child in node.children:
            if child.is_dir:
                self.write_directories(child, node.cluster)

    def write_boot_sector(self) -> None:
        boot = bytearray(SECTOR)
        boot[0:3] = b"\xEB\x58\x90"
        boot[3:11] = b"TALEEQ  "
        struct.pack_into("<H", boot, 11, SECTOR)
        boot[13] = self.sectors_per_cluster
        struct.pack_into("<H", boot, 14, RESERVED_SECTORS)
        boot[16] = NUMBER_OF_FATS
        struct.pack_into("<H", boot, 17, 0)
        struct.pack_into("<H", boot, 19, 0)
        boot[21] = 0xF8
        struct.pack_into("<H", boot, 22, 0)
        struct.pack_into("<H", boot, 24, 63)
        struct.pack_into("<H", boot, 26, 255)
        struct.pack_into("<I", boot, 28, 0)
        struct.pack_into("<I", boot, 32, self.total_sectors)
        struct.pack_into("<I", boot, 36, self.fat_sectors)
        struct.pack_into("<H", boot, 40, 0)
        struct.pack_into("<H", boot, 42, 0)
        struct.pack_into("<I", boot, 44, 2)
        struct.pack_into("<H", boot, 48, 1)
        struct.pack_into("<H", boot, 50, 6)
        boot[64] = 0x80
        boot[66] = 0x29
        struct.pack_into("<I", boot, 67, 0x54414C51)
        boot[71:82] = b"TALEEQ OS  "
        boot[82:90] = b"FAT32   "
        boot[510:512] = b"\x55\xAA"
        self.image[0:SECTOR] = boot

        fsinfo = bytearray(SECTOR)
        struct.pack_into("<I", fsinfo, 0, 0x41615252)
        struct.pack_into("<I", fsinfo, 484, 0x61417272)
        struct.pack_into("<I", fsinfo, 488, len(self.fat) - self.next_cluster)
        struct.pack_into("<I", fsinfo, 492, self.next_cluster)
        struct.pack_into("<I", fsinfo, 508, 0xAA550000)
        self.image[SECTOR:2 * SECTOR] = fsinfo
        self.image[6 * SECTOR:7 * SECTOR] = boot
        self.image[7 * SECTOR:8 * SECTOR] = fsinfo

    def write_fats(self) -> None:
        fat_bytes = bytearray(len(self.fat) * 4)
        for index, value in enumerate(self.fat):
            struct.pack_into("<I", fat_bytes, index * 4, value)
        for copy in range(NUMBER_OF_FATS):
            start = (RESERVED_SECTORS + copy * self.fat_sectors) * SECTOR
            self.image[start:start + len(fat_bytes)] = fat_bytes

    def write(self, destination: Path) -> None:
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(self.image)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--esp", type=Path, required=True, help="ESP source directory")
    parser.add_argument("--out", type=Path, required=True, help="output raw image")
    parser.add_argument("--size-mb", type=int, default=64)
    args = parser.parse_args()

    if not args.esp.is_dir():
        raise SystemExit(f"ESP directory not found: {args.esp}")
    tree = build_tree(args.esp)
    image = Fat32Image(args.size_mb * 1024 * 1024)
    image.assign(tree)
    image.write_directories(tree)
    image.write_fats()
    image.write_boot_sector()
    image.write(args.out)
    print(f"wrote {args.out} ({args.size_mb} MiB FAT32, {image.cluster_count} clusters)")


if __name__ == "__main__":
    main()
