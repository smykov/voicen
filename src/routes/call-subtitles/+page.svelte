<script lang="ts">
  // The call-subtitles window (specs/008-call-live-subtitles contracts/ipc.md "Window
  // call-subtitles" and "Page"; FR-013, FR-014, FR-017; T-313 analysis invariant).
  //
  // - It shows exactly the view with the highest rev it has received, whether that came as the
  //   call_subtitles_state reply or as a subtitles://view event: `newer()` decides for both, so
  //   an older view that arrives late changes nothing and is never confirmed. The listeners are
  //   registered first, then call_subtitles_state is invoked. A refused listen or a rejected
  //   reply shows nothing of its own, never the rejection text; the listener stays, so the
  //   shell's next view is shown.
  // - The entries are drawn in the wire's order, as text nodes, in a column anchored to its
  //   bottom: what does not fit is cut at the top, so the oldest rows go first and the newest
  //   phrase's end stays visible (decisions #542). The browser does the clipping; nothing is
  //   measured in script. A mark (failed / waiting) flows after what precedes it, so the marks
  //   after the newest line share that line's last row instead of pushing it out at 96 px.
  // - Texts of the page's own are rendered with `t` in the view's `lang`, set in the same
  //   update as the view; the page reads no settings and no browser language.
  // - call_subtitles_drawn { rev } is invoked once per shown rev, in the frame after that rev's
  //   DOM update; two views within one frame give one call with the newer rev.
  // - The drag area is the top strip (a primary press outside the "off" button); the eight
  //   edges are explicit handles. Both call the tauri api's own window commands.
  import { onMount } from "svelte";
  import { setLanguage, t } from "$lib/i18n";
  import { drawn, off, onView, startDrag, startResize, subtitlesState, type SubtitleTrack, type SubtitleView } from "$lib/callSubtitles/subtitlesApi";
  import { clampStyle, newer } from "$lib/callSubtitles/view";

  let shown = $state.raw<SubtitleView | null>(null);

  /** The frame in which the shown rev will be confirmed; 0 while none is pending. */
  let frame = 0;

  function show(next: SubtitleView): void {
    // The language first, in the same update: the new view never shows in the old one.
    setLanguage(next.lang);
    shown = next;
    if (frame === 0) frame = requestAnimationFrame(confirmDrawn);
  }

  /** After the DOM update of the frame: the shell may skip everything up to the shown rev. */
  function confirmDrawn(): void {
    frame = 0;
    if (shown !== null) drawn(shown.rev).catch(() => null);
  }

  function labelId(track: SubtitleTrack): "speaker.me" | "speaker.other" {
    return track === "mic" ? "speaker.me" : "speaker.other";
  }

  // Off, drag and resize: a refusal shows nothing of its own.
  function onOff(): void {
    off().catch(() => null);
  }

  /** A primary press on the strip, outside the "off" button, drags the window. */
  function onStripPointerDown(event: PointerEvent): void {
    if (event.button !== 0) return;
    if (event.target instanceof Element && event.target.closest("button") !== null) return;
    startDrag().catch(() => null);
  }

  function onHandlePointerDown(event: PointerEvent, direction: "North" | "NorthEast" | "East" | "SouthEast" | "South" | "SouthWest" | "West" | "NorthWest"): void {
    if (event.button !== 0) return;
    startResize(direction).catch(() => null);
  }

  onMount(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    (async () => {
      // Only the IPC calls are caught; an exception of the page's own code is not swallowed.
      const stop = await onView((next) => {
        if (newer(shown, next)) show(next);
      }).catch(() => null);
      // No view listener: nothing could update what a reply shows, so stop here.
      if (stop === null) return;
      unlisten = stop;
      if (disposed) {
        stop();
        return;
      }
      // A rejected reply: the listener stays, so the shell's next view is shown.
      const current = await subtitlesState().catch(() => null);
      if (current !== null && newer(shown, current) && !disposed) show(current);
    })();
    return () => {
      disposed = true;
      if (frame !== 0) cancelAnimationFrame(frame);
      unlisten?.();
    };
  });
</script>

{#if shown !== null}
  {@const style = clampStyle(shown.style)}
  <div class="subtitles" style:--panel-alpha={style.opacity / 100}>
    <div class="strip" role="presentation" data-testid="subtitles-strip" onpointerdown={onStripPointerDown}>
      {#if style.clickThrough}
        <span class="hint">{t("subtitles.off_hint")}</span>
      {/if}
      <button type="button" class="off" data-testid="subtitles-off" disabled={style.clickThrough} onclick={onOff}>
        {t("subtitles.off")}
      </button>
    </div>

    <div class="lines" role="list" data-testid="subtitles-lines" style:--font-px="{style.fontPx}px">
      <div class="flow" role="presentation">
        {#each shown.entries as entry, index (entry.id)}
          {#if entry.kind === "line"}
            {#if index > 0}<br />{/if}
            <div role="listitem" class="entry"><span class="label">{t(labelId(entry.track))}</span><span class="text">{entry.text}</span></div>
          {:else}
            <div role="listitem" class="entry" class:failed={entry.kind === "failed"}>
              <span class="label">{t(labelId(entry.track))}</span><span class="mark">{entry.kind === "waiting" ? "…" : "!"}</span>
            </div>
          {/if}
        {/each}
      </div>
    </div>

    <div class="handle north" role="presentation" data-testid="subtitles-resize-north" onpointerdown={(event) => onHandlePointerDown(event, "North")}></div>
    <div class="handle south" role="presentation" data-testid="subtitles-resize-south" onpointerdown={(event) => onHandlePointerDown(event, "South")}></div>
    <div class="handle east" role="presentation" data-testid="subtitles-resize-east" onpointerdown={(event) => onHandlePointerDown(event, "East")}></div>
    <div class="handle west" role="presentation" data-testid="subtitles-resize-west" onpointerdown={(event) => onHandlePointerDown(event, "West")}></div>
    <div class="handle corner northeast" role="presentation" data-testid="subtitles-resize-northeast" onpointerdown={(event) => onHandlePointerDown(event, "NorthEast")}></div>
    <div class="handle corner northwest" role="presentation" data-testid="subtitles-resize-northwest" onpointerdown={(event) => onHandlePointerDown(event, "NorthWest")}></div>
    <div class="handle corner southeast" role="presentation" data-testid="subtitles-resize-southeast" onpointerdown={(event) => onHandlePointerDown(event, "SouthEast")}></div>
    <div class="handle corner southwest" role="presentation" data-testid="subtitles-resize-southwest" onpointerdown={(event) => onHandlePointerDown(event, "SouthWest")}></div>
  </div>
{/if}

<style>
  :global(html),
  :global(body) {
    margin: 0;
    height: 100%;
    overflow: hidden;
    background: transparent;
  }

  /* The panel's background carries the opacity (an alpha), never an element that holds text. */
  .subtitles {
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: rgb(20 20 20 / var(--panel-alpha));
    color: #f5f5f5;
    font-family: "Segoe UI", system-ui, sans-serif;
  }

  .strip {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
    height: 16px;
    padding: 0 6px;
    cursor: move;
    user-select: none;
  }

  .hint {
    min-width: 0;
    overflow: hidden;
    color: #bdbdbd;
    font-size: 10.5px;
    line-height: 1;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  /* The clipping column: anchored to its bottom, so overflow is cut at the top only. */
  .lines {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    overflow: hidden;
    padding: 0 6px;
    /* The rows of a line come from its text; a row of marks alone stays at this size. */
    font-size: 11px;
    line-height: 1.2;
  }

  .flow {
    flex: none;
    overflow-wrap: anywhere;
  }

  .entry {
    display: inline;
  }

  /* A gap between two entries that share a row (a <br> separates the others). */
  .entry + .entry .label {
    margin-left: 0.4em;
  }

  /* Track is marked by more than colour: the label text is always there. */
  .label {
    margin-right: 4px;
    color: #bdbdbd;
    font-size: calc(var(--font-px) * 0.62);
    font-weight: 600;
  }

  .text {
    font-size: var(--font-px);
  }

  .mark {
    color: #bdbdbd;
    font-size: calc(var(--font-px) * 0.62);
  }

  .entry.failed .mark {
    color: #ef5350;
  }

  .handle {
    position: absolute;
    z-index: 1;
  }

  .north,
  .south {
    left: 8px;
    right: 8px;
    height: 3px;
    cursor: ns-resize;
  }

  .north {
    top: 0;
  }

  .south {
    bottom: 0;
  }

  .east,
  .west {
    top: 8px;
    bottom: 8px;
    width: 3px;
    cursor: ew-resize;
  }

  .east {
    right: 0;
  }

  .west {
    left: 0;
  }

  .corner {
    width: 8px;
    height: 8px;
  }

  .northeast {
    top: 0;
    right: 0;
    cursor: nesw-resize;
  }

  .northwest {
    top: 0;
    left: 0;
    cursor: nwse-resize;
  }

  .southeast {
    right: 0;
    bottom: 0;
    cursor: nwse-resize;
  }

  .southwest {
    bottom: 0;
    left: 0;
    cursor: nesw-resize;
  }

  .off {
    flex: none;
    height: 14px;
    padding: 0 6px;
    border: 1px solid rgb(255 255 255 / 30%);
    border-radius: 3px;
    background: transparent;
    color: inherit;
    font-size: 10.5px;
    line-height: 1;
    cursor: pointer;
  }

  .off:disabled {
    color: #8a8a8a;
    border-color: rgb(255 255 255 / 15%);
    cursor: default;
  }
</style>
