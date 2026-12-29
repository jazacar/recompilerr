import sys

blocks = [b"x" * (16 * 1024 * 1024) for _ in range(int(sys.argv[1]) // 16)]
print(f"PROBE-USED {len(blocks) * 16} MB", flush=True)
