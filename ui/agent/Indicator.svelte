<script lang="ts">
  // Indicateur de séance (SPEC.md, REJ-4, AGENT-2) : toujours visible
  // pendant la séance ; l'élève peut le réduire ou le déplacer, pas le
  // fermer. Il énonce les restrictions en cours (MAIT-1) et le mode
  // examen (EXAM-1), et ouvre le panneau élève (AGENT-3). On y demande de
  // l'aide d'un seul geste (AIDE-1) ; une pastille signale un nouveau
  // message (CHAT-4) ; il dit tout le temps que l'écran du poste est
  // montré à la classe (DIFF-3) et rouvre la diffusion fermée (DIFF-6).
  // Il nomme les autres consoles jointes à la séance (MULTI-9).
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import Icon from '$shared/Icon.svelte';
  import { hhmm } from '$shared/time';
  import { andList } from '$shared/text';
  import { comm } from './comm.svelte';

  type SessionView = { teacher: string; with: string[]; ends_at_ms: number };
  type RestrictionsView = { exam_ends_at_ms: number | null; items: string[] };

  let session: SessionView | null = $state(null);
  let restrictions: RestrictionsView = $state({ exam_ends_at_ms: null, items: [] });
  let compact = $state(false);
  const exam = $derived(restrictions.exam_ends_at_ms);
  const c = $derived(comm.v);
  const waiting = $derived(c?.help.t === 'waiting');
  const sharing = $derived(c?.sharing && !c.sharing.asking ? c.sharing : null);
  const lines = $derived([...(sharing ? [`${sharing.teacher} montre votre écran à la classe.`] : []), ...restrictions.items]);

  invoke<{ session: SessionView | null; restrictions: RestrictionsView }>('indicator_state').then((s) => {
    session = s.session;
    restrictions = s.restrictions;
  });
  listen<SessionView | null>('session', (e) => (session = e.payload));
  listen<RestrictionsView>('restrictions', (e) => (restrictions = e.payload));

  function toggle() {
    compact = !compact;
    invoke('indicator_compact', { compact });
  }
</script>

<div class="bar" class:exam={exam !== null} data-tauri-drag-region role="status">
  <div class="line" data-tauri-drag-region>
    <span class="dot" aria-hidden="true"></span>
    {#if session}
      {#if compact}
        <span class="text" data-tauri-drag-region>
          {exam !== null ? 'Examen' : 'Séance'} · <span class="mono">{hhmm(exam ?? session.ends_at_ms)}</span>
          {#if sharing}<Icon name="cast" size={13} />{:else if restrictions.items.length}<Icon name="lock" size={13} />{/if}
        </span>
      {:else if exam !== null}
        <span class="text" data-tauri-drag-region>
          <Icon name="exam" size={15} /> Séance d'examen en cours jusqu'à <span class="mono">{hhmm(exam)}</span>.
        </span>
      {:else}
        <span class="text" data-tauri-drag-region>
          Ce poste est relié à la séance de <b>{session.teacher}</b>{#if session.with.length}, avec <b>{andList(session.with)}</b>,{/if} jusqu'à
          <span class="mono">{hhmm(session.ends_at_ms)}</span>.
        </span>
      {/if}
    {/if}
    {#if c?.cast?.hidden && !compact}
      <button type="button" class="panel" onclick={() => invoke('show_cast')} title={`${c.cast.source} partage son écran`}><Icon name="cast" size={15} />Voir la diffusion</button>
    {/if}
    <button type="button" class="help" class:on={waiting} aria-pressed={waiting} onclick={() => invoke('set_help', { on: !waiting })}
      title={waiting ? 'Annuler ma demande d’aide' : 'Demander de l’aide à l’enseignant'}>
      <Icon name="hand" size={16} />{#if !compact}{waiting ? (c?.help.t === 'waiting' && c.help.rank ? `Rang ${c.help.rank}` : 'Demande envoyée') : 'Aide'}{:else}<span class="sr">Aide</span>{/if}
    </button>
    <button type="button" class="panel" onclick={() => invoke('show_panel')} title="TP, fichiers reçus, conversation, sondage">
      {#if compact}<Icon name="list" size={16} /><span class="sr">Ouvrir le panneau Surveo</span>{:else}Surveo{/if}
      {#if c?.unread}<span class="badge" aria-label={`${c.unread} message${c.unread > 1 ? 's' : ''} non lu${c.unread > 1 ? 's' : ''}`}>{c.unread}</span>{/if}
    </button>
    <button type="button" onclick={toggle} aria-label={compact ? 'Agrandir l’indicateur' : 'Réduire l’indicateur'} title={compact ? 'Agrandir' : 'Réduire'}>
      <Icon name={compact ? 'plus' : 'minus'} size={16} />
    </button>
  </div>
  {#if !compact && lines.length}
    <div class="items" class:share={sharing} data-tauri-drag-region>
      <Icon name={sharing ? 'cast' : 'lock'} size={13} />
      <span data-tauri-drag-region>{lines.join(' · ')}</span>
    </div>
  {/if}
</div>

<style>
  :global(body[data-window='indicator']) { background: transparent; overflow: hidden; }
  .bar {
    height: 100vh; display: flex; flex-direction: column; justify-content: center; gap: 2px; padding: 0 6px 0 14px;
    background: var(--bar); color: var(--bar-ink); border-radius: 10px; font-size: 14px;
    cursor: move; user-select: none; white-space: nowrap; overflow: hidden;
  }
  .bar.exam { box-shadow: inset 0 0 0 2px #bc8cff; }
  .line { display: flex; align-items: center; gap: 9px; min-height: 32px; }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: #3fb950; flex: none; }
  .text { flex: 1; overflow: hidden; text-overflow: ellipsis; }
  .text :global(.ic) { vertical-align: -2px; }
  .items { display: flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--bar-muted); padding: 0 0 4px 18px; overflow: hidden; }
  .items span { overflow: hidden; text-overflow: ellipsis; }
  button.panel, button.help { width: auto; padding: 0 10px; font-weight: 700; font-size: 13.5px; gap: 5px; position: relative; }
  button.help.on { background: #d29922; color: #0d1117; }
  .badge { min-width: 17px; height: 17px; border-radius: 99px; background: #d29922; color: #0d1117; font-size: 11.5px; display: inline-flex; align-items: center; justify-content: center; padding: 0 4px; }
  .items.share { color: #f0f6fc; font-weight: 700; }
  .items.share :global(.ic) { color: #58a6ff; }
  button {
    border: 0; background: var(--bar-2); color: var(--bar-ink); border-radius: 7px; width: 30px; height: 30px;
    display: inline-flex; align-items: center; justify-content: center; cursor: pointer; flex: none;
  }
</style>
