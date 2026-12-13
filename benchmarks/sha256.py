# SHA-256 benchmark, translated from benchmarks/sha256.psh and lib/std/sha256.psh
# Heavy on 32-bit integer arithmetic, bit manipulation and array indexing

import math
import time

# Round constants
K = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5,
    0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
    0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
    0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
    0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
    0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]

# Returns the SHA-256 digest of a bytearray or str, as 32 bytes
def sha256(data):
    hasher = SHA256()
    hasher.update(data)
    return hasher.digest()

# Incremental SHA-256 hasher
class SHA256:
    def __init__(self):
        self.h = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
            0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
        ]

        self.w = [0] * 64

        # The start of an incomplete block, waiting for more data
        self.buf = bytearray(64)
        self.buf_len = 0

        # Message length so far, in bytes
        self.msg_len = 0

    # Appends data to the message, as a bytearray or a str
    def update(self, data):
        data_bytes = to_bytes(data)
        n = len(data_bytes)
        i = 0

        self.msg_len = self.msg_len + n

        # Complete a block started by an earlier update
        if self.buf_len > 0:
            take = min(64 - self.buf_len, n)
            self.buf[self.buf_len : self.buf_len + take] = data_bytes[0:take]
            self.buf_len = self.buf_len + take
            i = take

            if self.buf_len < 64:
                return

            compress(self.h, self.w, self.buf, 0)
            self.buf_len = 0

        # Whole blocks are read straight from the input
        while i + 64 <= n:
            compress(self.h, self.w, data_bytes, i)
            i = i + 64

        # Keep the rest for later
        rem = n - i
        self.buf[0:rem] = data_bytes[i:n]
        self.buf_len = rem

    # Returns the digest of the message so far, as 32 bytes. The hasher is
    # left unchanged, so more data can still be appended afterwards.
    def digest(self):
        h = self.h[0:8]

        # Padding is a 1 bit, zeros, then the length in bits as a 64-bit
        # big-endian number, which may spill into a second block
        tail_len = 64 if self.buf_len < 56 else 128
        tail = bytearray(tail_len)
        tail[0 : self.buf_len] = self.buf[0 : self.buf_len]
        tail[self.buf_len] = 0x80

        # Write the 64-bit big-endian bit length at the end of the padding
        bit_len = self.msg_len * 8
        for i in range(8):
            tail[tail_len - 1 - i] = (bit_len >> (i * 8)) & 0xFF

        # Compress the remaining padded block(s)
        for offset in range(0, tail_len, 64):
            compress(h, self.w, tail, offset)

        # Serialize the eight 32-bit state words in big-endian byte order
        out = bytearray(32)
        for i in range(8):
            out[i * 4] = h[i] >> 24
            out[i * 4 + 1] = (h[i] >> 16) & 0xFF
            out[i * 4 + 2] = (h[i] >> 8) & 0xFF
            out[i * 4 + 3] = h[i] & 0xFF

        return out

# Mixes one 64-byte block of bytes, starting at offset, into the state h.
# The message schedule w is passed in so that it can be reused.
def compress(h, w, data_bytes, offset):
    MASK = 0xFFFFFFFF

    # Read the 16 big-endian words of this block
    for i in range(16):
        j = offset + i * 4
        w[i] = (
            (data_bytes[j] << 24)
            | (data_bytes[j + 1] << 16)
            | (data_bytes[j + 2] << 8)
            | data_bytes[j + 3]
        )

    # Extend into the remaining 48 words
    for i in range(16, 64):
        x = w[i - 15]
        s0 = (((x >> 7) | (x << 25)) ^ ((x >> 18) | (x << 14)) ^ (x >> 3)) & MASK
        y = w[i - 2]
        s1 = (((y >> 17) | (y << 15)) ^ ((y >> 19) | (y << 13)) ^ (y >> 10)) & MASK
        w[i] = (w[i - 16] + s0 + w[i - 7] + s1) & MASK

    a = h[0]
    b = h[1]
    c = h[2]
    d = h[3]
    e = h[4]
    f = h[5]
    g = h[6]
    hh = h[7]

    # Run the 64 compression rounds
    for i in range(64):
        s1 = (((e >> 6) | (e << 26)) ^ ((e >> 11) | (e << 21)) ^ ((e >> 25) | (e << 7))) & MASK
        ch = (e & f) ^ ((e ^ MASK) & g)
        temp1 = (hh + s1 + ch + K[i] + w[i]) & MASK
        s0 = (((a >> 2) | (a << 30)) ^ ((a >> 13) | (a << 19)) ^ ((a >> 22) | (a << 10))) & MASK
        maj = (a & b) ^ (a & c) ^ (b & c)
        temp2 = (s0 + maj) & MASK

        hh = g
        g = f
        f = e
        e = (d + temp1) & MASK
        d = c
        c = b
        b = a
        a = (temp1 + temp2) & MASK

    h[0] = (h[0] + a) & MASK
    h[1] = (h[1] + b) & MASK
    h[2] = (h[2] + c) & MASK
    h[3] = (h[3] + d) & MASK
    h[4] = (h[4] + e) & MASK
    h[5] = (h[5] + f) & MASK
    h[6] = (h[6] + g) & MASK
    h[7] = (h[7] + hh) & MASK

# Returns the bytes of a bytearray or str
def to_bytes(data):
    if isinstance(data, str):
        return bytearray(data.encode("utf-8"))

    assert isinstance(data, (bytearray, bytes))
    return data

# Runs the SHA-256 self-test and benchmark
def main():
    # Check the digest of "abc" against the known SHA-256 test vector
    test = sha256("abc").hex()
    expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"

    if test != expected:
        print("SHA-256 self-test FAILED")
        print("  got:      " + test)
        print("  expected: " + expected)
        return

    # Hash a buffer filled with a simple byte pattern
    NUM_BYTES = 8 * 1536 * 1024
    data = bytearray(NUM_BYTES)
    for i in range(NUM_BYTES):
        data[i] = i & 0xFF

    start_time = time.monotonic()
    d = sha256(data)
    end_time = time.monotonic()

    time_ms = (end_time - start_time) * 1000
    bytes_per_sec = math.floor(NUM_BYTES * 1000 / max(time_ms, 0.001))

    print(f"SHA-256 of {NUM_BYTES:,} bytes took {time_ms:.1f} ms")
    print(f"throughput: {bytes_per_sec:,} bytes/s")
    print(f"digest: {d.hex()}")

main()
