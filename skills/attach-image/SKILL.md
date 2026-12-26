---
name: attach-image
description: "Inspect screenshots, diagrams, photos or scans with vision; not pixel math."
---

# Attach Image

`print(await attach_image.run("a.png", "b.jpg"))` attaches PNG, JPEG, GIF or WebP for visual inspection. To measure, crop, resize, hash or compare without using context, use `PIL.Image.open(path)` in the REPL.

- For PNG/JPEG ≤1568 px per side and ≤500 KB, use `read` directly. Larger images resize to 1568 px long side or the model limit; PNG if it fits, else JPEG. Disk files stay unchanged. Compressed animations keep frame one; JPEG flattens transparency to gray. Excessive pixel counts are refused.
- An unsupported file or a model without vision raises an error with the reason; do not retry it.
