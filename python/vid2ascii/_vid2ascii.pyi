"""Type stubs for the native extension."""

from typing import Optional, Sequence, Union

ATLAS_GRID: int
"""Glyph tiles per atlas axis."""

BytesLike = Union[bytes, bytearray, memoryview, Sequence[int], Sequence[Sequence[int]]]

class RenderMode:
    """Rendering mode. Comparable with ``int`` (0=ramp, 1=halfblock, 2=structural)."""

    RAMP: "RenderMode"
    HALFBLOCK: "RenderMode"
    STRUCTURAL: "RenderMode"

class Converter:
    """Reusable converter. Create once, call :meth:`convert` per frame."""

    def __init__(
        self,
        cols: int = 120,
        mode: Union[RenderMode, int, str, None] = None,
        sub: int = 2,
        aspect: float = 0.5,
        ramp: Optional[str] = None,
        invert: bool = False,
        gamma: float = 1.0,
    ) -> None:
        """Build a converter.

        ``cols`` is the output width in characters (``0`` = one per pixel).
        ``sub`` is the number of subcells per cell edge in structural mode.
        ``aspect`` is the cell height/width ratio (0.5 for terminal cells).
        """

    def set_source(self, src_w: int, src_h: int) -> int:
        """Declare the source size and return the resulting row count."""

    def convert(
        self,
        frame: BytesLike,
        width: Optional[int] = None,
        height: Optional[int] = None,
        stride: Optional[int] = None,
    ) -> str:
        """Convert an 8-bit grayscale frame and return the ASCII text.

        ``frame`` may be any buffer-protocol object (``bytes``, ``bytearray``,
        ``memoryview``, ``array.array``, a NumPy array) or a sequence of rows.
        A 2-D buffer supplies its own shape; a flat one needs ``width`` and
        ``height``. ``stride`` is the row length in bytes when padded.
        """

    def convert_rgb(
        self,
        frame: BytesLike,
        channels: int,
        width: Optional[int] = None,
        height: Optional[int] = None,
    ) -> str:
        """Convert interleaved RGB/RGBA (``channels`` 3 or 4) and return text."""

    def cells(self) -> bytes:
        """Glyph ids of the last frame, ``cols * rows`` bytes."""

    def text(self) -> str:
        """Text of the last frame."""

    def atlas(self) -> bytes:
        """Static glyph atlas (256 tiles of 8x8, one byte per pixel)."""

    def glyph_char(self, id: int) -> str:
        """The character for a glyph id."""

    def glyph_id(self, c: str) -> int:
        """Glyph id for a character, or ``-1``."""

    @property
    def cols(self) -> int:
        """Current output columns."""

    @property
    def rows(self) -> int:
        """Current output rows."""

    @property
    def requested_cols(self) -> int:
        """Configured column count (0 means auto)."""

    @requested_cols.setter
    def requested_cols(self, value: int) -> None: ...
    @property
    def sub(self) -> int:
        """Subcells per cell edge (structural mode)."""
    @sub.setter
    def sub(self, value: int) -> None: ...
    @property
    def aspect(self) -> float: ...
    @aspect.setter
    def aspect(self, value: float) -> None: ...
    @property
    def gamma(self) -> float: ...
    @gamma.setter
    def gamma(self, value: float) -> None: ...
    @property
    def invert(self) -> bool: ...
    @invert.setter
    def invert(self, value: bool) -> None: ...
    @property
    def dither(self) -> float: ...
    @dither.setter
    def dither(self, value: float) -> None: ...
    @property
    def mode(self) -> RenderMode: ...
    @mode.setter
    def mode(self, value: Union[RenderMode, int, str]) -> None: ...
    @property
    def atlas_grid(self) -> int: ...

def to_ascii(
    frame: BytesLike,
    cols: int = 120,
    mode: Union[RenderMode, int, str, None] = None,
    sub: int = 2,
    aspect: float = 0.5,
    ramp: Optional[str] = None,
    width: Optional[int] = None,
    height: Optional[int] = None,
    stride: Optional[int] = None,
) -> str:
    """One-shot conversion. Prefer :class:`Converter` for repeated frames."""
