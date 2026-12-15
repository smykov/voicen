<script lang="ts">
  // The Calls window (label `calls`; specs/007-call-mode-record contracts/ipc.md, T-143;
  // docs/decisions/calls-ui.md). It renders only what the shell sends, through
  // $lib/calls/callsApi and settings_get:
  // - the list in calls_list order (never re-sorted, D1); titles and names are wire text;
  //   date and time are the written digits of startedAt (D2, $lib/calls/view);
  // - a row's actions are `actionsFor(state)` (D3); a damaged row opens no detail;
  // - transcript text reaches the DOM only as text nodes, search matches as <mark> around
  //   text segments (D5), never as markup;
  // - a refused command (rename and delete included) shows one alert with
  //   `callErrorMessage(error)`, an id and its args (D4); a cancelled export shows nothing;
  //   the alert remembers which load set it (list, detail), and that load's next success
  //   clears it (a list error is not cleared by a detail reply, nor an action error by either);
  // - the language and the call hotkey are the saved settings' (settings_get,
  //   settings://changed); a language change refetches the list, whose damaged titles core
  //   renders in the UI language (D8). calls://changed refetches the list and the open
  //   detail of that call (not while that call's delete is in flight); calls://open selects
  //   that call;
  // - rename (D9): the detail's heading and each speaker have an inline editor when
  //   `canRename(state)`; the typed text goes to the shell as is, a shown name changes only
  //   from the shell's answer (or a refetch), and a refusal keeps the editor open with the
  //   typed text. Delete asks first in a modal alertdialog; Keep and Escape send nothing.
  import { onMount } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { setLanguage, t } from "$lib/i18n";
  import { getSettings, type SettingsView } from "$lib/settings/settingsApi";
  import {
    copyMarkdown,
    deleteCall,
    exportCall,
    getCall,
    listCalls,
    onCallsChanged,
    onCallsOpen,
    onSettingsChanged,
    openFolder,
    renameCall,
    renameSpeaker,
    transcribeCall,
    type CallDetail,
    type CallList,
    type CallRef,
    type CallSummary,
    type Speaker,
  } from "$lib/calls/callsApi";
  import {
    ACTION_LABEL,
    actionsFor,
    callErrorMessage,
    canRename,
    failedMessageId,
    formatDuration,
    formatLineTime,
    formatStartedAt,
    noMatches,
    segmentsFor,
    speakerColor,
    stateMessageId,
    type CallAction,
    type CallErrorMessage,
  } from "$lib/calls/view";

  let list = $state.raw<CallList | null>(null);
  let hotkey = $state("");
  /** The call whose detail is shown (or being fetched); null = none. */
  let selected = $state.raw<CallRef | null>(null);
  let detail = $state.raw<CallDetail | null>(null);
  let query = $state("");
  /**
   * The one shown error (catalog id and its args) and what set it, or null. `list` /
   * `detail`: a refused calls_list / calls_get, cleared when that fetch next succeeds;
   * `other`: an action, a rename, a delete or the IPC setup, cleared only by the next action,
   * rename, delete or selection.
   */
  let error = $state.raw<(CallErrorMessage & { source: "list" | "detail" | "other" }) | null>(null);
  const showError = (message: CallErrorMessage, source: "list" | "detail" | "other") =>
    (error = { id: message.id, args: message.args, source });
  const clearErrorOf = (source: "list" | "detail") => {
    if (error?.source === source) error = null;
  };
  /** Generations: a reply of an older fetch is dropped. */
  let listGeneration = 0;
  let detailGeneration = 0;

  /** The open inline editor (one at a time) and its typed text, which is sent as is. */
  let editing = $state.raw<{ kind: "title" } | { kind: "speaker"; speaker: Speaker["id"] } | null>(null);
  let draft = $state("");
  let renaming = $state(false);
  /** The call whose Delete waits for the confirmation; null = no dialog. */
  let confirming = $state.raw<CallSummary | null>(null);
  /** The calls whose calls_delete is in flight: a calls://changed for one does not refetch its detail. */
  const deleting = new SvelteSet<string>();

  const sameRef = (a: CallRef | null, b: CallRef) => a !== null && a.root === b.root && a.id === b.id;
  const refKey = (ref: CallRef) => `${ref.root}\n${ref.id}`;

  function applySettings(view: SettingsView) {
    setLanguage(view.settings.ui_language);
    hotkey = view.settings.calls.hotkey;
  }

  async function refreshList() {
    const generation = ++listGeneration;
    try {
      const next = await listCalls();
      if (generation === listGeneration) {
        list = next;
        clearErrorOf("list");
      }
    } catch (refusal) {
      if (generation === listGeneration) showError(callErrorMessage(refusal), "list");
    }
  }

  async function loadDetail(ref: CallRef) {
    const generation = ++detailGeneration;
    try {
      const next = await getCall(ref.root, ref.id);
      if (generation === detailGeneration && sameRef(selected, ref)) {
        detail = next;
        clearErrorOf("detail");
      }
    } catch (refusal) {
      if (generation === detailGeneration && sameRef(selected, ref)) {
        detail = null;
        showError(callErrorMessage(refusal), "detail");
      }
    }
  }

  function select(ref: CallRef) {
    if (!sameRef(selected, ref)) {
      selected = { root: ref.root, id: ref.id };
      detail = null;
      query = "";
      editing = null;
    }
    error = null;
    void loadDetail(ref);
  }

  function startRename(next: { kind: "title" } | { kind: "speaker"; speaker: Speaker["id"] }, current: string) {
    editing = next;
    draft = current;
  }

  function cancelRename() {
    editing = null;
  }

  /**
   * Sends the typed text as is (core's name check decides). On success the shown names come
   * from the shell's answer and the list is refetched; on a refusal the editor stays open with
   * the typed text and the alert shows the mapped message.
   */
  async function saveRename(event: SubmitEvent) {
    event.preventDefault();
    const edit = editing;
    const open = detail;
    if (edit === null || open === null || renaming) return;
    const ref: CallRef = { root: open.summary.root, id: open.summary.id };
    error = null;
    renaming = true;
    try {
      if (edit.kind === "title") {
        const summary = await renameCall(ref.root, ref.id, draft);
        if (detail !== null && sameRef(selected, ref)) {
          ++detailGeneration;
          detail = { ...detail, summary };
        }
      } else {
        const next = await renameSpeaker(ref.root, ref.id, edit.speaker, draft);
        if (sameRef(selected, ref)) {
          ++detailGeneration;
          detail = next;
        }
      }
      if (editing === edit) editing = null;
      void refreshList();
    } catch (refusal) {
      showError(callErrorMessage(refusal), "other");
    } finally {
      renaming = false;
    }
  }

  function renameKeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      cancelRename();
    }
  }

  /** Focuses an editor's input when it opens. */
  function focusOnOpen(input: HTMLInputElement) {
    input.focus();
  }

  /** Opens the confirmation as a modal: the rest of the page is inert while it is shown. */
  function showModal(dialog: HTMLDialogElement): () => void {
    dialog.showModal();
    return () => dialog.close();
  }

  function keepCall() {
    confirming = null;
  }

  /**
   * The confirmed delete: one calls_delete, then the list is refetched. A deleted open call
   * closes its detail and leaves no alert of its own; a refusal shows the mapped message.
   */
  async function confirmDelete() {
    const call = confirming;
    if (call === null) return;
    confirming = null;
    const ref: CallRef = { root: call.root, id: call.id };
    error = null;
    deleting.add(refKey(ref));
    try {
      await deleteCall(ref.root, ref.id);
      if (sameRef(selected, ref)) {
        ++detailGeneration;
        selected = null;
        detail = null;
        editing = null;
        query = "";
        clearErrorOf("detail");
      }
      await refreshList();
    } catch (refusal) {
      showError(callErrorMessage(refusal), "other");
    } finally {
      deleting.delete(refKey(ref));
    }
  }

  /**
   * One calls_transcribe (T-148). The shown state comes only from the shell: its answer
   * replaces the row, an open detail of that call is refetched (a ready call's transcript is
   * removed), then the list is refetched. A refusal reaches `run`'s catch unchanged.
   */
  async function transcribe(call: CallSummary) {
    const ref: CallRef = { root: call.root, id: call.id };
    const summary = await transcribeCall(ref.root, ref.id);
    if (list !== null) {
      list = { ...list, calls: list.calls.map((c) => (sameRef(c, ref) ? summary : c)) };
    }
    if (sameRef(selected, ref)) void loadDetail(ref);
    void refreshList();
  }

  async function run(action: CallAction, call: CallSummary) {
    error = null;
    try {
      switch (action) {
        case "copy":
          await copyMarkdown(call.root, call.id);
          break;
        case "exportMd":
          await exportCall(call.root, call.id, "md");
          break;
        case "exportJson":
          await exportCall(call.root, call.id, "json");
          break;
        case "transcribe":
        case "transcribeAgain":
          await transcribe(call);
          break;
        case "openFolder":
          await openFolder(call.root, call.id);
          break;
        case "delete":
          // Asks first (D9); calls_delete is sent only by the dialog's Delete.
          confirming = call;
          break;
      }
    } catch (refusal) {
      showError(callErrorMessage(refusal), "other");
    }
  }

  function speakerName(id: string): string {
    return detail?.speakers.find((s) => s.id === id)?.name ?? id;
  }

  const showNoMatches = $derived(detail !== null && noMatches(detail.lines, query));

  onMount(() => {
    const unlisteners: (() => void)[] = [];
    let disposed = false;
    const keep = (stop: () => void) => {
      if (disposed) stop();
      else unlisteners.push(stop);
    };
    (async () => {
      // Listeners first, so no change between them and the first fetch is lost.
      try {
        keep(
          await onCallsChanged((ref) => {
            void refreshList();
            if (sameRef(selected, ref) && !deleting.has(refKey(ref))) void loadDetail(ref);
          }),
        );
        keep(await onCallsOpen((ref) => select(ref)));
        keep(
          await onSettingsChanged((view) => {
            applySettings(view);
            void refreshList();
          }),
        );
      } catch {
        showError({ id: "error.ipc_unavailable", args: {} }, "other");
      }
      try {
        applySettings(await getSettings());
      } catch {
        showError({ id: "error.ipc_unavailable", args: {} }, "other");
      }
      await refreshList();
    })();
    return () => {
      disposed = true;
      for (const stop of unlisteners) stop();
    };
  });
</script>

<main class="calls" data-testid="calls-page">
  {#if error !== null}
    <p class="error" role="alert">{t(error.id, error.args)}</p>
  {/if}

  {#if list !== null}
    {#each list.unavailableRoots as root (root)}
      <p class="root-unavailable" data-testid="call-root-unavailable">{t("calls.root_unavailable", { root })}</p>
    {/each}

    {#if list.calls.length === 0}
      <p class="empty" data-testid="call-empty">{t("calls.empty", { hotkey })}</p>
    {:else}
      <ul class="list" data-testid="call-list">
        {#each list.calls as call (`${call.root}\n${call.id}`)}
          <li class="row" class:selected={sameRef(selected, call)} data-testid="call-row">
            {#if call.state === "damaged"}
              <span class="title" data-testid="call-title">{call.title}</span>
            {:else}
              <button type="button" class="title select" data-testid="call-select" onclick={() => select(call)}>
                <span data-testid="call-title">{call.title}</span>
              </button>
            {/if}
            <span class="date" data-testid="call-date">{formatStartedAt(call.startedAt)}</span>
            <span class="duration" data-testid="call-duration">{formatDuration(call.durationMs)}</span>
            <span class="state" data-testid="call-state">{t(stateMessageId(call.state))}</span>
            {#if call.state === "failed" && call.failReason !== undefined}
              <span class="reason" data-testid="call-reason">{t(failedMessageId(call.failReason))}</span>
            {/if}
            <span class="actions" data-testid="call-actions">
              {#each actionsFor(call.state) as action (action)}
                <button type="button" onclick={() => run(action, call)}>{t(ACTION_LABEL[action])}</button>
              {/each}
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}

  {#if detail !== null}
    {@const renamable = canRename(detail.summary.state)}
    <section class="detail" data-testid="call-detail">
      <div class="detail-head">
        <h2>{detail.summary.title}</h2>
        {#if renamable && editing?.kind !== "title"}
          <button
            type="button"
            data-testid="call-rename"
            onclick={() => detail !== null && startRename({ kind: "title" }, detail.summary.title)}
            >{t("calls.rename")}</button
          >
        {/if}
      </div>
      {#if renamable && editing?.kind === "title"}
        {@render editor("call-rename-title", t("calls.rename_title_label"))}
      {/if}
      <ul class="speakers" data-testid="call-speakers">
        {#each detail.speakers as speaker (speaker.id)}
          <li class="speaker-row">
            <span class="swatch" style:background-color={speakerColor(speaker.id)}></span>
            <span class="speaker">{speaker.name}</span>
            {#if renamable && editing?.kind === "speaker" && editing.speaker === speaker.id}
              {@render editor("call-rename-speaker", t("calls.rename_speaker_label"))}
            {:else if renamable}
              <button
                type="button"
                data-testid="speaker-rename"
                onclick={() => startRename({ kind: "speaker", speaker: speaker.id }, speaker.name)}
                >{t("calls.rename")}</button
              >
            {/if}
          </li>
        {/each}
      </ul>
      <label class="search">
        {t("calls.search")}
        <input type="search" bind:value={query} />
      </label>
      {#if showNoMatches}
        <p class="no-matches">{t("calls.no_matches")}</p>
      {/if}
      <ol class="lines">
        {#each detail.lines as line, i (i)}
          <li class="line" data-testid="call-line">
            <span class="time" data-testid="line-time">{formatLineTime(line.startMs)}</span>
            <span class="swatch" data-testid="speaker-swatch" style:background-color={speakerColor(line.speaker)}></span>
            <span class="speaker" data-testid="line-speaker">{speakerName(line.speaker)}</span>
            <span class="text" data-testid="line-text"
              >{#each segmentsFor(line.text, query) as segment, j (j)}{#if segment.mark}<mark>{segment.text}</mark
                  >{:else}{segment.text}{/if}{/each}</span
            >
          </li>
        {/each}
      </ol>
    </section>
  {/if}

  {#if confirming !== null}
    <dialog
      class="dialog"
      role="alertdialog"
      aria-labelledby="call-delete-message"
      {@attach showModal}
      oncancel={(event) => {
        // Escape keeps the call; the block above removes the dialog.
        event.preventDefault();
        keepCall();
      }}
    >
      <p id="call-delete-message">{t("calls.delete_confirm")}</p>
      <div class="dialog-actions">
        <button type="button" onclick={keepCall}>{t("calls.delete_keep")}</button>
        <button type="button" onclick={confirmDelete}>{t("calls.delete")}</button>
      </div>
    </dialog>
  {/if}
</main>

{#snippet editor(inputId: string, label: string)}
  <form class="rename" onsubmit={saveRename}>
    <label for={inputId}>{label}</label>
    <input id={inputId} type="text" bind:value={draft} onkeydown={renameKeydown} {@attach focusOnOpen} />
    <button type="submit" disabled={renaming}>{t("calls.rename_save")}</button>
    <button type="button" onclick={cancelRename}>{t("calls.rename_cancel")}</button>
  </form>
{/snippet}

<style>
  .calls {
    font:
      14px/20px "Segoe UI",
      system-ui,
      sans-serif;
    padding: 12px 16px;
  }

  .error {
    color: #b00020;
  }

  .list,
  .lines {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 6px 0;
    border-bottom: 1px solid #ddd;
  }

  .row.selected {
    background: #eef4fb;
  }

  .select {
    border: none;
    background: none;
    padding: 0;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .title {
    flex: 1 1 12em;
    font-weight: 600;
  }

  .date,
  .duration,
  .time {
    font-variant-numeric: tabular-nums;
  }

  .actions {
    display: flex;
    gap: 4px;
  }

  .line {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 2px 0;
  }

  .swatch {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }

  .speaker {
    font-weight: 600;
  }

  .text {
    white-space: pre-wrap;
  }

  .detail-head,
  .speaker-row,
  .rename {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .speakers {
    list-style: none;
    margin: 0 0 8px;
    padding: 0;
  }

  .dialog {
    max-width: 28rem;
    padding: 1rem 1.25rem;
    border: none;
    border-radius: 6px;
    background: #fff;
    box-shadow: 0 4px 16px rgb(0 0 0 / 25%);
  }

  .dialog::backdrop {
    background: rgb(0 0 0 / 35%);
  }

  .dialog-actions {
    display: flex;
    gap: 1rem;
    justify-content: flex-end;
  }
</style>
