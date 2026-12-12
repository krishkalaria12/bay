// Desktop globals installed by bay-script-engine. Import this file for types only.
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
/** Secret entries are null. Read a separately granted value through bay.secrets. */
export type Settings = Readonly<Record<string, string | boolean | null>>;
type Disconnect = () => void;
type Handler<T> = (input: T) => Json | void | Promise<Json | void>;
type Orientation = "horizontal" | "vertical";

export interface BrowserSnapshot {
  window: { id: string; spaceId: string; activeTabId: string | null };
  profile: { id: string };
  spaces: { id: string; name: string }[];
  tabs: { id: string; spaceId: string; title: string; url: string; pinned: boolean }[];
  groups: { id: string; spaceId: string; name: string; tabIds: string[]; pinned: boolean }[];
  splits: { id: string; tabIds: string[]; orientation: Orientation; sizes: number[] }[];
}

export type Mutation = { windowId: string; profileId: string } & (
  | { action: "open"; url: string; background?: boolean }
  | { action: "navigate"; tabId: string; url: string }
  | { action: "activate" | "close"; tabId: string }
  | { action: "pin"; tabId: string; pinned: boolean }
  | { action: "move"; tabId: string; index: number }
  | { action: "moveToSpace"; tabId: string; spaceId: string }
  | { action: "group"; tabIds: string[]; name?: string }
  | { action: "ungroup"; groupId: string }
  | { action: "split"; tabIds: string[]; orientation: Orientation; sizes?: number[] }
  | { action: "unsplit"; splitId: string }
  | { action: "switchSpace"; spaceId: string }
  | { action: "createSpace" | "createProfile"; name: string }
  | { action: "renameSpace"; spaceId: string; name: string }
);

type Session = { tabId: string; session: string };
export interface Page {
  control(action: { action: "attach"; tabId: string }): Promise<{ session: string }>;
  control(action: Session & { action: "snapshot" }): Promise<{ url: string; title: string; text: string }>;
  control(action: Session & { action: "screenshot" }): Promise<{ mimeType: "image/jpeg"; data: string }>;
  control(action: Session & ({ action: "scroll"; deltaY: number } | { action: "click"; selector: string } | { action: "detach" })): Promise<true>;
}

export type Change = { name: "browser.changed"; cursor: string };

/** Standard padded Base64, including for text carried in binary stream chunks. */
type Base64 = string;
type Named = { name: string };
type Store = { scope?: "plugin" | "profile" };
type FilePath = { root: string; path: string };
type ProcessId = { id: number };
type TerminalSize = { cols: number; rows: number };
type Stream = { handle: number };
export type NetworkChunk = { pending: true } | { status: number; url: string } | { data: Base64; text?: boolean } | { done: true };
export type ProcessChunk = { stream: "stdout" | "stderr"; data: Base64 } | { exit: number | null } | null;
export type TimerEvent = { name: string; id: number };
export type FolderChoice = { name: string; granted: boolean };

export interface Resources {
  storage: {
    get(options: Store & { key: string }): Promise<Json>;
    set(options: Store & { key: string; value: Json }): Promise<true>;
    delete(options: Store & { key: string }): Promise<true>;
    version(options?: Store): Promise<number>;
    migrate(options: Store & { from: number; values: Record<string, Json> }): Promise<number>;
    rollback(options?: Store): Promise<number>;
    append(options: Store & { line: string }): Promise<true>;
    log(options?: Store): Promise<string>;
  };
  files: {
    /** Opens the chooser. Use onPicked for the user's decision. */
    pick(options: Named): Promise<true>;
    onPicked(handler: Handler<FolderChoice>): Disconnect;
    read(options: FilePath): Promise<Base64>;
    write(options: FilePath & { data: Base64 }): Promise<true>;
    watch(options: FilePath & { cursor?: string }): Promise<{ cursor: string; changed: boolean }>;
  };
  clipboard: {
    read(): Promise<string | null>;
    write(options: { text: string }): Promise<true>;
  };
  secrets: {
    get(options: Named): Promise<string | null>;
    set(options: Named & { value: string }): Promise<true>;
    delete(options: Named): Promise<true>;
  };
  network: {
    fetch(options: {
      url: string;
      method?: "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE";
      headers?: Record<string, string>;
      data?: Base64;
    }): Promise<Stream>;
    websocket(options: { url: string }): Promise<Stream>;
    tcp(options: { address: string }): Promise<Stream>;
    local(options: { path: string }): Promise<Stream>;
    read(options: Stream): Promise<NetworkChunk>;
    write(options: Stream & { data: Base64; text?: boolean }): Promise<true>;
    cancel(options: Stream): Promise<true>;
  };
  process: {
    spawn(options: { path: string; args?: string[]; pty?: TerminalSize }): Promise<ProcessId>;
    read(options: ProcessId): Promise<ProcessChunk>;
    write(options: ProcessId & { data: Base64 }): Promise<true>;
    closeStdin(options: ProcessId): Promise<true>;
    resize(options: ProcessId & TerminalSize): Promise<true>;
    kill(options: ProcessId): Promise<true>;
  };
  workers: {
    run(options: Named & { source: string; input?: Json }): Promise<Json>;
  };
  timers: {
    sleep(options: Named & { ms: number }): Promise<true>;
    set(options: Named & { ms: number }): Promise<number>;
    cancel(options: TimerEvent): Promise<boolean>;
    on(handler: Handler<TimerEvent>): Disconnect;
  };
}

export type ViewColor = "text" | "muted" | "accent" | "success" | "warning" | "danger";
/** Layout dimensions are whole logical pixels. Colors are opaque #RRGGBB. */
export interface ViewStyle {
  background?: `#${string}`;
  foreground?: `#${string}`;
  padding?: number;
  gap?: number;
  radius?: number;
  fontSize?: number;
  bold?: boolean;
  width?: number;
  height?: number;
  grow?: boolean;
  align?: "start" | "center";
  justify?: "between" | "center";
}
type WithStyle = { style?: ViewStyle };
type Common = { key?: string; color?: ViewColor; animate?: "fade" | "pulse" };
type Widget = { label: string; active?: boolean; detail?: string; action?: Handler<null> };
type Shape = { type: "rect" | "circle"; x: number; y: number; width: number; height: number; color: ViewColor };
type Fields = {
  input: { label: string; value?: string; placeholder?: string; clearOnSubmit?: boolean; action: Handler<string> };
  toggle: { label: string; checked?: boolean; action: Handler<boolean> };
  image: { label: string; data: Base64; width: number; height: number };
  canvas: { width: number; height: number; shapes: Shape[] };
  viewport: { tabId: string };
  web: { url: string };
};
type Layout = "row" | "column" | "list";
type WidgetType = "tab" | "tile" | "group" | "folder" | "hover";
export type NativeView = Common &
  (
    | ({ type: "row" | "column"; children: NativeView[] } & WithStyle)
    | { type: "list"; children: NativeView[] }
    | ({ type: "text" | "markdown"; text: string } & WithStyle)
    | ({ type: WidgetType } & Widget & WithStyle)
    | ({ type: "button"; action: Handler<null> } & Widget & WithStyle)
    | { [K in keyof Fields]: { type: K } & Fields[K] }[keyof Fields]
  );
type TextContent = string | number | (string | number)[];
type LabelOrChildren = { label: string; children?: never } | { children: TextContent; label?: never };
type TextOrChildren = { text: string; children?: never } | { children: TextContent; text?: never };
type Child = NativeView | null | boolean | undefined | Child[];
type Tags = {
  [K in Layout]: Common & { children?: Child } & (K extends "list" ? object : WithStyle);
} & {
  [K in WidgetType]: Common & Widget & WithStyle;
} & {
  [K in keyof Fields]: Common & Fields[K];
} & {
  text: Common & WithStyle & TextOrChildren;
  markdown: Common & WithStyle & TextOrChildren;
  button: Common & WithStyle & Omit<Widget, "label" | "action"> & LabelOrChildren & { action: Handler<null> };
};
type Slot = "left" | "right" | "top" | "bottom";
type Mount = { view: NativeView; windowId?: string } & ({ slot: Slot; mode: "replace" | "append" } | { slot: "root"; mode: "replace" });
export type DialogResult = { id: number; value: string | boolean | null };
type ShortcutKey =
  | "a"
  | "b"
  | "c"
  | "d"
  | "e"
  | "f"
  | "g"
  | "h"
  | "i"
  | "j"
  | "k"
  | "l"
  | "m"
  | "n"
  | "o"
  | "p"
  | "q"
  | "r"
  | "s"
  | "t"
  | "u"
  | "v"
  | "w"
  | "x"
  | "y"
  | "z";
export interface NativeUI {
  element<K extends keyof Tags>(type: K, props: Tags[K]): NativeView;
  readonly Fragment: "column";
  mount(options: Mount): Promise<true>;
  unmount(options: { slot: Slot | "root"; windowId?: string }): Promise<true>;
  dialog(options: { title: string; message: string; confirm?: string }): Promise<number>;
  quickPick(options: { title: string; items: string[] }): Promise<number>;
  notify(options: { message: string }): Promise<true>;
  shortcut(options: { name: `ctrl-alt-shift-${ShortcutKey}`; command: string }): Promise<true>;
  onResult(handler: Handler<DialogResult>): Disconnect;
  /** Browser-initiated disposal, such as closing a window or losing a live viewport. */
  onDisposed(handler: Handler<{ windowId: string; slot: Slot | "root" }>): Disconnect;
}

type PageIntegration = { origin: string; world: "MAIN" | "ISOLATED" } & (
  | { script: string; style?: string; extension?: never }
  | { script?: never; style: string; extension?: never }
  | { extension: string; script?: never; style?: never }
);

export interface BayPlugin extends Resources {
  ui: NativeUI;
  integrations: {
    register(options: PageIntegration): Promise<true>;
  };
  browser: {
    snapshot(): Promise<BrowserSnapshot>;
    mutate(action: Mutation): Promise<{ id: string }>;
  };
  page: Page;
  commands: { on(id: string, handler: Handler<Json>): Disconnect };
  events: {
    on(name: Change["name"], handler: Handler<Change>): Disconnect;
    since(cursor?: string): Promise<{ cursor: string; resync: boolean; events: Change[] }>;
  };
  hooks: { on(name: string, handler: Handler<Json>): Disconnect };
  tools: {
    register(name: string, handler: Handler<Json>): Disconnect;
    call(plugin: string, name: string, args?: Json): Promise<Json>;
  };
  settings: {
    get(): Promise<Settings>;
    onChange(handler: Handler<Settings>): Disconnect;
  };
  liveSources: { on(id: string, handler: Handler<Json>): Disconnect };
  views: { onSelect(id: string, handler: Handler<Json>): Disconnect };
  links: { decide(handler: Handler<Json>): Disconnect };
}

declare global {
  const bay: BayPlugin;
  namespace JSX {
    type Element = NativeView;
    type IntrinsicElements = Tags;
    interface ElementChildrenAttribute {
      children: unknown;
    }
  }
}
