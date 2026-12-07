<script lang="ts">
  // In-app glyphs: Lucide (ISC), imported one by one so unused icons are tree-shaken.
  import { devicePixelRatio } from 'svelte/reactivity/window';
  import AlarmClock from '@lucide/svelte/icons/alarm-clock';
  import ArrowLeftRight from '@lucide/svelte/icons/arrow-left-right';
  import BookOpen from '@lucide/svelte/icons/book-open';
  import ClipboardIcon from '@lucide/svelte/icons/clipboard';
  import Clock from '@lucide/svelte/icons/clock';
  import Check from '@lucide/svelte/icons/check';
  import Code from '@lucide/svelte/icons/code';
  import Columns2 from '@lucide/svelte/icons/columns-2';
  import Coffee from '@lucide/svelte/icons/coffee';
  import Copy from '@lucide/svelte/icons/copy';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import FileText from '@lucide/svelte/icons/file-text';
  import Files from '@lucide/svelte/icons/files';
  import Folder from '@lucide/svelte/icons/folder';
  import GripVertical from '@lucide/svelte/icons/grip-vertical';
  import Image from '@lucide/svelte/icons/image';
  import Info from '@lucide/svelte/icons/info';
  import KeyRound from '@lucide/svelte/icons/key-round';
  import LayoutDashboard from '@lucide/svelte/icons/layout-dashboard';
  import Mail from '@lucide/svelte/icons/mail';
  import Music from '@lucide/svelte/icons/music';
  import NotebookPen from '@lucide/svelte/icons/notebook-pen';
  import PanelLeftClose from '@lucide/svelte/icons/panel-left-close';
  import PanelLeftOpen from '@lucide/svelte/icons/panel-left-open';
  import Palette from '@lucide/svelte/icons/palette';
  import Pause from '@lucide/svelte/icons/pause';
  import Pencil from '@lucide/svelte/icons/pencil';
  import Pin from '@lucide/svelte/icons/pin';
  import Pipette from '@lucide/svelte/icons/pipette';
  import Play from '@lucide/svelte/icons/play';
  import Plus from '@lucide/svelte/icons/plus';
  import RectangleHorizontal from '@lucide/svelte/icons/rectangle-horizontal';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Save from '@lucide/svelte/icons/save';
  import SlidersHorizontal from '@lucide/svelte/icons/sliders-horizontal';
  import ScanText from '@lucide/svelte/icons/scan-text';
  import Settings from '@lucide/svelte/icons/settings';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import SkipBack from '@lucide/svelte/icons/skip-back';
  import SkipForward from '@lucide/svelte/icons/skip-forward';
  import Text from '@lucide/svelte/icons/text-align-start';
  import X from '@lucide/svelte/icons/x';

  const icons = {
    text: Text,
    html: Code,
    files: Files,
    image: Image,
    pin: Pin,
    gear: Settings,
    open: ExternalLink,
    x: X,
    copy: Copy,
    plus: Plus,
    edit: Pencil,
    folder: Folder,
    clock: Clock,
    mail: Mail,
    'key-round': KeyRound,
    'shield-check': ShieldCheck,
    music: Music,
    play: Play,
    pause: Pause,
    prev: SkipBack,
    next: SkipForward,
    clipboard: ClipboardIcon,
    overview: LayoutDashboard,
    coffee: Coffee,
    'scan-text': ScanText,
    pipette: Pipette,
    notebook: NotebookPen,
    palette: Palette,
    convert: ArrowLeftRight,
    download: Download,
    refresh: RefreshCw,
    'nav-close': PanelLeftClose,
    'nav-open': PanelLeftOpen,
    save: Save,
    note: FileText,
    alarm: AlarmClock,
    book: BookOpen,
    check: Check,
    grip: GripVertical,
    hide: EyeOff,
    half: Columns2,
    full: RectangleHorizontal,
    customize: SlidersHorizontal,
    info: Info,
  };
  let { name, size = 14 }: { name: keyof typeof icons; size?: number } = $props();
  const Glyph = $derived(icons[name]);
  // Crisp at any scaling (125%, 150%…): Lucide is drawn on a 24-unit grid with 2-unit strokes, and 14 CSS px is
  // 17.5 device px at 125%. Chromium then snaps the box and stretches the drawing, and ~1.2-1.75 px strokes straddle
  // pixels: soft, smeared edges. So the box is a whole number of device pixels and the stroke a whole number too.
  const dpr = $derived(devicePixelRatio.current ?? 1);
  const px = $derived(Math.round(size * dpr));
  const stroke = $derived((Math.max(1, Math.round(px / 12)) * 24) / px); // in grid units: whole device px
</script>

<Glyph size={px / dpr} strokeWidth={stroke} aria-hidden="true" />
