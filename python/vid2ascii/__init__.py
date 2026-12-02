"""Real-time video to ASCII conversion.

The conversion engine is Rust (see ``crates/core``); this package is a thin
Python layer over it, so it accepts ordinary buffers and returns strings.

```python
import vid2ascii

conv = vid2ascii.Converter(cols=120, mode="structural")
conv.set_source(1280, 720)

text = conv.convert(gray_bytes, width=1280, height=720)
print(text)
```

Frames are 8-bit grayscale. Colour conversion is deliberately *not* part of the
core: pass luma you already have, or use :meth:`Converter.convert_rgb`.
"""

from ._vid2ascii import (
    ATLAS_GRID,
    Converter,
    RenderMode,
    to_ascii,
)

__all__ = ["Converter", "RenderMode", "to_ascii", "ATLAS_GRID", "__version__"]
__version__ = "0.1.0"
