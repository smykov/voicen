<script lang="ts">
  // The subtitles trial page (T-303, spec 008 G01; decisions #510). Throwaway: it exists
  // only behind `voicen.exe --subtitles-trial` and is removed with the window in T004.
  //
  // - The shell's clickable rect is the top strip of CONTROL_BAR_HEIGHT (40 CSS px,
  //   src-tauri/src/call_subtitles_trial.rs); the rest of the window is click-through. So
  //   the bar is fixed at the top, exactly 40 px high, and holds the warning and its
  //   dismiss button, inset from the top and side edges (a press on an edge starts a resize).
  // - Dismiss is local: it hides the warning text; the bar stays, since it is also the
  //   top-edge resize handle.
  // - No IPC and no Tauri API: the window has no capability.
  // - Texts are plain English literals, not catalog ids: the catalogs are core's and this
  //   page is never shown to a user outside the owner's trial (T003).
  let dismissed = $state(false);
</script>

<div class="bar">
  {#if dismissed}
    <span class="text">Dismissed</span>
  {:else}
    <span class="text">Trial window: subtitles are sample text</span>
    <button type="button" onclick={() => (dismissed = true)}>Dismiss</button>
  {/if}
</div>

<div class="panel">
  <p><span class="speaker">Me:</span> Sample subtitle line for the click-through check.</p>
  <p><span class="speaker">Other:</span> Click this text: the window below should get the click.</p>
</div>

<style>
  :global(html),
  :global(body) {
    margin: 0;
    overflow: hidden;
    background: transparent;
    color: #f5f5f5;
    font:
      14px/18px "Segoe UI",
      system-ui,
      sans-serif;
  }

  .bar {
    box-sizing: border-box;
    position: fixed;
    top: 0;
    left: 0;
    width: 100vw;
    height: 40px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 12px;
    overflow: hidden;
    background: rgb(120 80 0 / 85%);
    user-select: none;
  }

  .text {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  button {
    flex: none;
    height: 26px;
    padding: 0 12px;
    border: 1px solid rgb(255 255 255 / 40%);
    border-radius: 4px;
    background: rgb(0 0 0 / 30%);
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .panel {
    box-sizing: border-box;
    position: fixed;
    top: 52px;
    left: 12px;
    right: 12px;
    padding: 8px 12px;
    border-radius: 6px;
    background: rgb(0 0 0 / 45%);
  }

  .panel p {
    margin: 0 0 4px;
  }

  .speaker {
    font-weight: 600;
  }
</style>
