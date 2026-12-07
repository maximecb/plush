# Python version of hash_map.psh, doing the same work and printing the
# same lines so the two can be compared.

import time

num_keys = 32_000
num_fills = 100
num_passes = 400

# Keys are spread out rather than consecutive, as ids or hashes would be
def make_int_keys():
    keys = []
    for i in range(num_keys):
        keys.append(i * 7_919)
    return keys

def make_str_keys():
    keys = []
    for i in range(num_keys):
        keys.append("key" + str(i * 7_919))
    return keys

def fill(keys):
    d = {}
    for i in range(len(keys)):
        d[keys[i]] = i
    return d

def time_fills(keys):
    start = time.monotonic()
    for f in range(num_fills):
        d = fill(keys)
        assert len(d) == len(keys)
    return (time.monotonic() - start) * 1000

def time_reads(keys):
    d = fill(keys)
    start = time.monotonic()
    sum = 0
    for p in range(num_passes):
        for i in range(len(keys)):
            sum = sum + d[keys[i]]
    ms = (time.monotonic() - start) * 1000

    # Guard against timing a loop that isn't finding what it should
    assert sum == num_passes * (len(keys) * (len(keys) - 1)) // 2
    return ms

def report(label, ms, num_ops):
    mops = num_ops / (ms * 1000.0)
    print(f"{label}: {ms:.1f} ms, {mops:.1f} Mops/s")

# Times both phases for one kind of key, and returns the total
def run(kind, keys):
    fill_ms = time_fills(keys)
    read_ms = time_reads(keys)
    report(kind + " fill", fill_ms, num_keys * num_fills)
    report(kind + " read", read_ms, num_keys * num_passes)
    return fill_ms + read_ms

int_ms = run("int", make_int_keys())
str_ms = run("str", make_str_keys())
report("total", int_ms + str_ms, 2 * num_keys * (num_fills + num_passes))
