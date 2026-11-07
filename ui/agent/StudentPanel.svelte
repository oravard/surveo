<script lang="ts">
  // Panneau élève (SPEC.md, AGENT-3, TP-5) : le TP et ses étapes, les
  // consignes de l'étape en cours, le temps indicatif, les fichiers joints,
  // la zone de dépôt des rendus et leurs accusés (RENDU-1 à RENDU-3), les
  // fichiers reçus (DISTRIB-3), le sondage (SONDAGE-2, SONDAGE-5), la
  // demande d'aide et son état (AIDE-1, AIDE-4) et la conversation avec
  // l'enseignant (CHAT-1, CHAT-5). Des textes courts, pour un collégien
  // (AGENT-5).
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import Icon from '$shared/Icon.svelte';
  import { hhmm, duration } from '$shared/time';
  import { markdown } from '$shared/markdown';
  import { andList } from '$shared/text';
  import type { PanelView } from '$shared/bindings/PanelView';
  import type { PanelRendu } from '$shared/bindings/PanelRendu';
  import PollQuestion from './PollQuestion.svelte';
  import { comm } from './comm.svelte';

  let v = $state<PanelView | null>(null);
  let now = $state(Date.now());
  let hover = $state(false);
  let open: number | null = $state(null);

  invoke<PanelView | null>('panel_state').then((p) => (v = p));
  listen<PanelView>('panel', (e) => (v = e.payload));
  setInterval(() => (now = Date.now()), 15000);
  getCurrentWebview().onDragDropEvent((e) => (hover = e.payload.type === 'enter' || e.payload.type === 'over'));

  const c = $derived(comm.v);
  let text = $state('');
  let thread: HTMLDivElement | undefined = $state();

  // Ce que l'élève a sous les yeux est lu (CHAT-4).
  $effect(() => {
    if (c?.unread && document.hasFocus()) invoke('read_chat');
  });
  window.addEventListener('focus', () => comm.v?.unread && invoke('read_chat'));
  $effect(() => {
    c?.lines.length;
    if (thread) thread.scrollTop = thread.scrollHeight;
  });

  async function say(e: SubmitEvent) {
    e.preventDefault();
    try {
      await invoke('say', { text });
      text = '';
    } catch {
      // Le motif s'affiche sous la conversation (CHAT-5).
    }
  }

  async function openFile(id: string) {
    await invoke('open_received', { id }).catch(() => {});
  }

  const tp = $derived(v?.tp ?? null);
  const current = $derived(tp && tp.current !== null ? tp.steps[tp.current] : null);
  const left = $derived(current && current.minutes ? tp!.current_since_ms + current.minutes * 60000 - now : null);

  function rendu(r: PanelRendu): string {
    switch (r.state.t) {
      case 'waiting': return `« ${r.name} » en attente d'envoi : la connexion avec l'enseignant est interrompue.`;
      case 'sending': return `« ${r.name} » : envoi en cours…`;
      case 'received': return `« ${r.name} » reçu par l'enseignant à ${hhmm(r.state.at_ms)}.`;
      case 'refused': return r.state.reason;
    }
  }

  function ended(): string {
    const e = v!.ended!;
    const head = e.t === 'session' ? 'Séance terminée.' : `Le TP « ${e.title} » est terminé.`;
    return e.pending === 0
      ? `${head} Vos rendus envoyés ont bien été reçus.`
      : `${head} ${e.pending} rendu${e.pending > 1 ? 's' : ''} ${e.pending > 1 ? 'seront envoyés' : 'sera envoyé'} dès que la connexion avec l'enseignant sera rétablie.`;
  }

  /** Un lien d'une consigne s'ouvre dans le navigateur, jamais ici. */
  function links(e: MouseEvent) {
    const a = (e.target as Element).closest?.('a[data-url]');
    if (a) {
      e.preventDefault();
      invoke('open_link', { url: a.getAttribute('data-url') });
    }
  }
</script>

<!-- Clic délégué aux liens des consignes, qui restent des liens au clavier. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<main onclick={links}>
  {#if !v}
    <p class="note">Chargement…</p>
  {:else}
    {#if v.ended}
      <section class="ended" role="status"><Icon name="check" size={18} /><p>{ended()}</p></section>
    {/if}

    {#if tp}
      <section>
        <h1>TP « {tp.title} »</h1>
        <ol class="steps">
          {#each tp.steps as s, i}
            <li class:cur={i === tp.current} class:done={s.done}>
              <label>
                <input type="checkbox" checked={s.done} onchange={(e) => invoke('set_step', { step: i, done: e.currentTarget.checked })} />
                <span>{s.objective}</span>
              </label>
              {#if i === tp.current}
                {#if left !== null}
                  <span class="time" class:late={tp.late}>
                    {tp.late ? 'Temps indicatif dépassé : continuez à votre rythme.' : `Temps indicatif restant : ${duration(left)}`}
                  </span>
                {/if}
                {#if s.instructions.trim()}<div class="md consigne">{@html markdown(s.instructions)}</div>{/if}
              {:else if s.instructions.trim()}
                <button type="button" class="link" onclick={() => (open = open === i ? null : i)}>{open === i ? 'Masquer les consignes' : 'Voir les consignes'}</button>
                {#if open === i}<div class="md consigne">{@html markdown(s.instructions)}</div>{/if}
              {/if}
            </li>
          {/each}
        </ol>
        {#if tp.current === null}<p class="ok">Toutes les étapes sont faites. Bravo !</p>{/if}
        <p class="note">Vous cochez vous-même les étapes terminées.</p>
        {#if tp.files.length}
          <h2>Fichiers du TP</h2>
          {#each tp.files as f (f.id)}
            <div class="file"><Icon name="file" size={16} /><span class="grow">{f.name}<small>{f.size}</small></span>
              {#if f.received}<button type="button" class="btn" onclick={() => invoke('open_received', { id: f.id })}>Ouvrir</button>{:else}<span class="note">réception…</span>{/if}
            </div>
          {/each}
        {/if}
      </section>
    {/if}

    {#if tp || v.rendus.length}
      <section>
        <h2>Rendre mon travail{tp && tp.expected ? ` · ${tp.received}/${tp.expected}` : ''}</h2>
        {#if v.can_submit}
          <div class="drop" class:hover>
            <Icon name="file" size={20} />
            <span>Glissez un fichier ici</span>
            <button type="button" class="btn" onclick={() => invoke('pick_rendu')}>Choisir un fichier…</button>
            <small>{v.limit} au plus. Votre fichier reste à sa place : Surveo en envoie une copie.</small>
          </div>
        {/if}
        {#if v.error}<p class="warn" role="alert">{v.error}</p>{/if}
        {#each v.rendus as r (r.id)}
          <p class="rendu" class:warn={r.state.t === 'refused' || r.state.t === 'waiting'}>
            <Icon name={r.state.t === 'received' ? 'check' : r.state.t === 'refused' ? 'x' : 'clock'} size={15} />{rendu(r)}
          </p>
        {/each}
      </section>
    {/if}

    {#if v.files.length}
      <section>
        <h2>Fichiers reçus</h2>
        {#each v.files as f (f.id)}
          <div class="file"><Icon name="file" size={16} /><span class="grow">{f.name}<small>{f.size}</small></span>
            {#if f.received}<button type="button" class="btn" onclick={() => invoke('open_received', { id: f.id })}>Ouvrir</button>{:else}<span class="note">réception…</span>{/if}
          </div>
        {/each}
        <div class="row">
          <button type="button" class="btn ghost" onclick={() => invoke('open_received', { id: null })}><Icon name="folder" size={15} />Ouvrir le dossier</button>
        </div>
        {#if v.removed_at_end}<p class="note">Ces fichiers seront retirés de ce poste à la fin de la séance : rendez votre travail avant.</p>{/if}
      </section>
    {/if}

    {#if v.poll}
      <section>
        <h2>Sondage de {v.teacher}</h2>
        <PollQuestion poll={v.poll} />
      </section>
    {/if}

    {#if c?.in_session}
      <section>
        <h2>Aide</h2>
        {#if c.help.t === 'waiting'}
          <p class="help" role="status"><Icon name="hand" size={16} />Demande envoyée : en attente{c.help.rank ? (c.help.rank === 1 ? ', vous êtes le premier' : `, rang ${c.help.rank}`) : ''}.</p>
          <div class="row"><button type="button" class="btn" onclick={() => invoke('set_help', { on: false })}>Annuler ma demande</button></div>
        {:else}
          {#if c.help.t === 'taken'}<p class="ok" role="status"><Icon name="check" size={15} />{c.teacher} a pris en compte votre demande.</p>{/if}
          <div class="row"><button type="button" class="btn primary" onclick={() => invoke('set_help', { on: true })}><Icon name="hand" size={16} />Demander de l'aide</button></div>
        {/if}
      </section>

      <section>
        <h2>Conversation avec {c.teacher}</h2>
        <div class="thread" bind:this={thread}>
          {#each c.lines as l (l.id)}
            <div class="bubble" class:me={!l.teacher}>
              {#if l.message}<span class="tag">Message</span>{:else if l.all}<span class="tag">À toute la classe</span>{/if}
              {l.text}
              {#if l.file}<button type="button" class="link" onclick={() => openFile(l.file!.id)}><Icon name="file" size={13} />Ouvrir « {l.file.name} »</button>{/if}
              <small>{l.teacher ? (l.author ?? c.teacher) : 'Vous'} · {hhmm(l.at_ms)}{!l.teacher && !l.sent ? ' · envoi en attente' : ''}</small>
            </div>
          {:else}
            {#if !c.with.length}<p class="note">Écrivez à {c.teacher} : lui seul lit ce que vous écrivez ici.</p>{/if}
          {/each}
        </div>
        <!-- Les consoles jointes lisent aussi la conversation (MULTI-9). -->
        {#if c.with.length}<p class="note">{andList([c.teacher, ...c.with])} lisent ce que vous écrivez ici.</p>{/if}
        <form class="inrow" onsubmit={say}>
          <input bind:value={text} maxlength={c.max_chars} autocomplete="off" aria-label={`Message à ${c.teacher}`} placeholder={`Écrire à ${c.teacher}…`} />
          <button class="btn" disabled={!text.trim()}>Envoyer</button>
        </form>
        {#if c.chat_error}<p class="warn" role="alert">{c.chat_error}</p>{/if}
      </section>
    {/if}

    {#if !tp && !v.ended && !v.files.length && !v.poll && !v.rendus.length && !c?.in_session}
      <p class="note empty">Rien pour l'instant. Le TP, les fichiers et les sondages de {v.teacher || 'l’enseignant'} apparaîtront ici.</p>
    {/if}
    {#if v.ends_at_ms}<p class="note foot">Séance jusqu'à {hhmm(v.ends_at_ms)}{v.connected ? '' : ' · connexion avec l’enseignant interrompue'}</p>{/if}
  {/if}
</main>

<style>
  main { padding: 14px 16px; display: flex; flex-direction: column; gap: 14px; min-height: 100vh; }
  section { display: flex; flex-direction: column; gap: 8px; }
  h1 { margin: 0; font-size: 18px; }
  h2 { margin: 0; font-size: 15.5px; }
  p { margin: 0; }
  .steps { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .steps li { border: 1px solid var(--line); border-radius: 9px; padding: 8px 10px; display: flex; flex-direction: column; gap: 6px; }
  .steps li.cur { border-color: var(--accent); background: var(--accent-soft); }
  .steps li.done span { color: var(--muted); text-decoration: line-through; }
  label { display: flex; align-items: flex-start; gap: 9px; cursor: pointer; font-weight: 700; }
  label input { margin-top: 3px; width: 17px; height: 17px; accent-color: var(--accent); flex: none; }
  .time { font-size: 13px; color: var(--muted); }
  .time.late { color: var(--late); font-weight: 700; }
  .consigne { background: var(--surface); border: 1px solid var(--line); border-radius: 8px; padding: 8px 10px; }
  .link { align-self: flex-start; background: none; border: 0; padding: 0; color: var(--accent); text-decoration: underline; cursor: pointer; font-size: 13px; }
  .ok { color: var(--ok); font-weight: 700; display: flex; align-items: center; gap: 6px; }
  .file { display: flex; align-items: center; gap: 8px; border: 1px solid var(--line); border-radius: 8px; padding: 6px 6px 6px 10px; font-size: 14px; }
  .file small { display: block; color: var(--muted); font-size: 12px; }
  .grow { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .drop {
    border: 2px dashed var(--line); border-radius: 10px; padding: 14px; display: flex; flex-direction: column; align-items: center; gap: 8px;
    text-align: center; color: var(--muted);
  }
  .drop.hover { border-color: var(--accent); background: var(--accent-soft); color: var(--accent); }
  .drop small { font-size: 12.5px; }
  .rendu { display: flex; gap: 6px; font-size: 14px; }
  .rendu :global(.ic) { margin-top: 2px; color: var(--ok); }
  .warn { color: var(--late); }
  .rendu.warn :global(.ic) { color: var(--late); }
  .ended { flex-direction: row; align-items: flex-start; gap: 8px; background: var(--ok-soft); border-radius: 10px; padding: 10px 12px; font-weight: 700; }
  .ended :global(.ic) { color: var(--ok); margin-top: 2px; }
  .row { display: flex; gap: 6px; }
  .empty { margin-top: 20px; text-align: center; }
  .foot { margin-top: auto; }
  .help { display: flex; align-items: center; gap: 7px; font-weight: 700; color: var(--help); }
  .thread { display: flex; flex-direction: column; gap: 6px; max-height: 260px; overflow: auto; padding: 2px; }
  .bubble { align-self: flex-start; max-width: 88%; background: var(--surface-2); border-radius: 10px 10px 10px 3px; padding: 6px 9px; overflow-wrap: anywhere; font-size: 14.5px; white-space: pre-wrap; }
  .bubble.me { align-self: flex-end; background: var(--accent-soft); border-radius: 10px 10px 3px 10px; }
  .bubble small { display: block; font-size: 11.5px; color: var(--muted); margin-top: 2px; white-space: normal; }
  .bubble .link { display: flex; align-items: center; gap: 4px; margin-top: 3px; }
  .tag { display: inline-block; font-size: 11px; font-weight: 700; color: var(--accent); margin-right: 5px; }
  .inrow { display: flex; gap: 6px; }
  .inrow input { flex: 1; min-width: 0; border: 1px solid var(--line); border-radius: 8px; padding: 6px 9px; background: var(--surface); }
</style>
