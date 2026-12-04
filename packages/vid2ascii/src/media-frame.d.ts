/**
 * Types for `@fsyahputra/vid2ascii/media-frame`.
 *
 * These mirror the host contract structurally (`MountContext`, `ContentHandle`)
 * so the package does not depend on any particular site's module layout.
 */

export type RGB = [number, number, number];

export interface ControlOption {
  label: string;
  value: string;
}

interface ControlBase {
  readonly id: string;
  label: string;
}

export interface SelectSpec extends ControlBase {
  kind: "select";
  value: string;
  options: readonly ControlOption[];
  onChange(value: string): void;
}

export interface SliderSpec extends ControlBase {
  kind: "slider";
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange(value: number): void;
}

export interface ToggleSpec extends ControlBase {
  kind: "toggle";
  checked: boolean;
  onChange(checked: boolean): void;
}

export interface TextSpec extends ControlBase {
  kind: "text";
  value: string;
  placeholder?: string;
  onChange(value: string): void;
}

export type ControlSpec = SelectSpec | SliderSpec | ToggleSpec | TextSpec;

export interface ControlsApi {
  select(options: Omit<SelectSpec, "kind" | "id">): void;
  slider(options: Omit<SliderSpec, "kind" | "id">): void;
  toggle(options: Omit<ToggleSpec, "kind" | "id">): void;
  text(options: Omit<TextSpec, "kind" | "id">): void;
}

export interface MountContext {
  readonly viewport: HTMLElement;
  readonly reducedMotion: boolean;
  setReady(): void;
  setError(reason?: string): void;
  controls(build: (api: ControlsApi) => void): void;
}

export interface ContentHandle {
  setActive(active: boolean): void;
  dispose(): void;
}

export type ContentFactory = (
  ctx: MountContext,
) => ContentHandle | Promise<ContentHandle>;

export type SourceKind = "synthetic" | "camera";

export interface Vid2AsciiOptions {
  /**
   * Read the current theme pair — `ink` is the glyph colour, `bg` the paper
   * behind it. Called at mount (before the renderer is built) and on every
   * theme change; the wrapper maps it to the renderer's `foreground` /
   * `background`. Returning `null` (or throwing) falls back to the defaults.
   */
  getColors?: () => { ink: string; bg: string } | null;
  /** Subscribe to theme changes; return an unsubscribe fn. */
  subscribeTheme?: (fn: () => void) => () => void;
  /** Custom wasm initialiser; defaults to the packaged `initWasm`. */
  initWasm?: () => Promise<unknown>;
  /** Initial source. The camera prompt only appears if this is `"camera"`. */
  source?: SourceKind;
  /** `getUserMedia` video constraints. */
  camera?: MediaTrackConstraints;
  /** Initial column count (40–480). */
  cols?: number;
}

/** Build a `ContentFactory` for a `MediaFrame.Content type="vid2ascii"` plate. */
export function createVid2AsciiContent(options?: Vid2AsciiOptions): ContentFactory;

export default createVid2AsciiContent;
