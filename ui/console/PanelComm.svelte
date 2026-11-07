<script lang="ts">
  // Communication de la séance dans le panneau (SPEC.md, PANNEAU-1) :
  // demandes d'aide dans leur ordre (AIDE-2, AIDE-3), diffusion en cours
  // avec son aperçu et la zone diffusée (DIFF-1, SPEC.md 4.9), messages
  // pas encore remis (MSG-5, RETOUR-2), conversations (CHAT-1, CHAT-3).
  // Une console jointe y lit tout ; elle écrit et traite les demandes avec
  // le rôle enseignant, la diffusion reste à la responsable (MULTI-8). Une
  // ligne écrite par une console jointe porte son nom (MULTI-9).
  import Icon from '$shared/Icon.svelte';
  import { hhmm, duration } from '$shared/time';
  import type { Zone } from '$shared/bindings/Zone';
  import { ui, call, castSrc, openConv, guest, canTalk } from './store.svelte';

  const session = $derived(ui.view!.session!);
  const stations = $derived(ui.view!.room?.stations ?? []);
  const cast = $derived(session.cast);
  const unread = $derived(session.chats.reduce((n, c) => n + c.unread, 0));
  const lead = $derived(!guest());
  const talk = $derived(canTalk());
  const me = $derived(ui.view!.setup?.teacher ?? '');
  /** Qui a écrit une ligne de l'enseignant, vu de cette console. */
  const author = (a: string | null) => (a === null ? (lead ? 'Vous' : session.teacher) : a === me && !lead ? 'Vous' : a);

  // Une nouvelle séance ne garde pas la conversation ouverte de la
  // précédente.
  let sessionId = '';
  $effect(() => {
    if (session.id !== sessionId) {
      if (sessionId) ui.conv = null;
      sessionId = session.id;
    }
  });

  // Une nouvelle diffusion attend sa première image.
  let castId = '';
  $effect(() => {
    const id = cast?.id ?? '';
    if (id !== castId) {
      castId = id;
      ui.castFrame = 0;
    }
  });

  // --- Conversation ouverte --------------------------------------------
  const conv = $derived(ui.conv);
  const thread = $derived(conv === null ? null : session.chats.find((c) => (conv === '*' ? c.member === null : c.member === conv)) ?? null);
  const convName = $derived(
    conv === '*' ? 'Toute la séance' : thread?.station ?? (stations.find((s) => s.member === conv) ? `poste ${stations.find((s) => s.member === conv)!.number}` : ''),
  );
  let text = $state('');
  let list: HTMLDivElement | undefined = $state();

  // Les nouvelles lignes d'une conversation ouverte sont lues.
  $effect(() => {
    if (conv && conv !== '*' && thread && thread.unread > 0) call('read_chat', { member: conv });
  });
  $effect(() => {
    thread?.lines.length;
    if (list) list.scrollTop = list.scrollHeight;
  });

  async function send(e: SubmitEvent) {
    e.preventDefault();
    if (!conv) return;
    if (await call('write_chat', { member: conv === '*' ? null : conv, text })) text = '';
  }

  // --- Zone diffusée, tracée sur l'aperçu --------------------------------
  type Drag = { x0: number; y0: number; x: number; y: number };
  let drag = $state<Drag | null>(null);
  let frame: HTMLDivElement | undefined = $state();

  function point(e: PointerEvent) {
    const r = frame!.getBoundingClientRect();
    return { x: Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), y: Math.min(1, Math.max(0, (e.clientY - r.top) / r.height)) };
  }

  function down(e: PointerEvent) {
    if (!cast || cast.source !== null) return;
    const p = point(e);
    drag = { x0: p.x, y0: p.y, x: p.x, y: p.y };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function move(e: PointerEvent) {
    if (drag) drag = { ...drag, ...point(e) };
  }

  /** La zone tracée sur l'aperçu, qui montre déjà la zone diffusée, est
   * ramenée à l'écran entier. */
  function up() {
    if (!drag || !cast) return;
    const d = drag;
    drag = null;
    const f = { x: Math.min(d.x0, d.x), y: Math.min(d.y0, d.y), w: Math.abs(d.x - d.x0), h: Math.abs(d.y - d.y0) };
    if (f.w < 0.05 || f.h < 0.05) return;
    const z: Zone = cast.zone ?? { x: 0, y: 0, w: 1, h: 1 };
    call('set_cast_zone', { zone: { x: z.x + f.x * z.w, y: z.y + f.y * z.h, w: f.w * z.w, h: f.h * z.h } });
  }

  const rect = $derived(drag ? { l: Math.min(drag.x0, drag.x), t: Math.min(drag.y0, drag.y), w: Math.abs(drag.x - drag.x0), h: Math.abs(drag.y - drag.y0) } : null);
  const shareText: Record<string, string> = {
    asking: "En attente de l'accord de l'élève : sur un poste personnel, rien ne part sans lui.",
    off: "En attente de la première image du poste…",
  };
</script>

<section class="psec" class:hot={session.help.length > 0}>
  <h3><Icon name="hand" size={15} />Demandes d'aide<span class="count mono">{session.help.length}</span></h3>
  {#if session.help.length === 0}
    <p class="note">Aucune demande en attente.</p>
  {:else}
    <ol class="queue">
      {#each session.help as h, i (h.member)}
        <li>
          <span class="ord mono">{i + 1}</span>
          <span class="who"><b>{h.station}</b><small>depuis {duration(ui.now - h.at_ms)}{h.online ? '' : ' · déconnecté'}</small></span>
          {#if talk}
            <button type="button" class="btn ghost" title="Écrire à ce poste" onclick={() => openConv(h.member)}><Icon name="msg" size={15} /><span class="sr">Écrire</span></button>
            <button type="button" class="btn" onclick={() => call('help_done', { member: h.member })}>Traité</button>
          {/if}
        </li>
      {/each}
    </ol>
    <p class="note">Dans l'ordre des demandes. « Traité » lève la demande et dit à l'élève qu'elle a été prise en compte.</p>
  {/if}
</section>

{#if cast}
  <section class="psec">
    <h3><Icon name="cast" size={15} />Diffusion<span class="count mono">{cast.receiving}/{cast.targets}</span></h3>
    <p class="note">{cast.source === null ? (lead ? 'Votre écran' : `L'écran de ${session.teacher}`) : `L'écran du ${cast.source_name}`}{cast.source === null && cast.zone ? ' (une zone)' : ''} · depuis {hhmm(cast.at_ms)}</p>
    {#if lead}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="frame" class:draw={cast.source === null} bind:this={frame} onpointerdown={down} onpointermove={move} onpointerup={up}>
        {#if ui.castFrame > 0}
          <img src={castSrc(ui.castFrame)} alt="Ce que voient les élèves" draggable="false" />
        {:else}
          <span class="note wait">{cast.source !== null ? shareText[cast.share.t] ?? 'Image en attente…' : "Image en attente : le système peut vous demander l'accord pour partager l'écran."}</span>
        {/if}
        {#if rect}<span class="zone" style:left={`${rect.l * 100}%`} style:top={`${rect.t * 100}%`} style:width={`${rect.w * 100}%`} style:height={`${rect.h * 100}%`}></span>{/if}
      </div>
    {/if}
    {#if cast.share.t === 'unavailable'}<p class="warn">{cast.share.reason}</p>{/if}
    {#if lead && cast.source === null}
      <p class="note">Tracez un rectangle sur l'aperçu pour ne diffuser qu'une partie de l'écran.</p>
    {/if}
    {#if lead}
      <div class="tools">
        {#if cast.source === null && cast.zone}<button type="button" class="btn" onclick={() => call('set_cast_zone', { zone: null })}>Tout l'écran</button>{/if}
        <button type="button" class="btn" onclick={() => call('stop_cast')}><Icon name="x" size={14} />Arrêter</button>
      </div>
    {/if}
  </section>
{/if}

{#if session.messages.length}
  <section class="psec">
    <h3><Icon name="msg" size={15} />Messages en attente</h3>
    <ul class="kv">
      {#each session.messages as m}
        <li>« {m.text.length > 60 ? m.text.slice(0, 60) + '…' : m.text} » · <span class="mono">{hhmm(m.at_ms)}</span> · {m.waiting.join(', ')} : remis à son retour</li>
      {/each}
    </ul>
  </section>
{/if}

<section class="psec" class:hot={unread > 0}>
  <h3><Icon name="msg" size={15} />Conversations<span class="count mono">{unread ? `${unread} non lu${unread > 1 ? 's' : ''}` : session.chats.length}</span></h3>
  {#if conv !== null}
    <button type="button" class="link" onclick={() => (ui.conv = null)}>← Toutes les conversations</button>
    <b>{convName}</b>
    <div class="thread" bind:this={list}>
      {#each thread?.lines ?? [] as l (l.id + (l.all ? '*' : ''))}
        <div class="bubble" class:me={l.teacher}>
          {#if l.message}<span class="tag">Message</span>{/if}{#if l.all && conv !== '*'}<span class="tag">À toute la séance</span>{/if}
          {l.text}
          {#if l.file}<span class="fileref"><Icon name="file" size={12} />{l.file}</span>{/if}
          <small>{l.teacher ? author(l.author) : convName} · {hhmm(l.at_ms)}</small>
        </div>
      {:else}
        <p class="note">Pas encore de message.</p>
      {/each}
    </div>
    {#if talk}
      <form class="inrow" onsubmit={send}>
        <input bind:value={text} maxlength="500" autocomplete="off" aria-label="Votre message"
          placeholder={conv === '*' ? 'Annonce à toute la séance…' : `Écrire au ${convName}…`} />
        <button class="btn primary" disabled={!text.trim()}>Envoyer</button>
      </form>
      {#if conv === '*'}<p class="note">L'annonce entre dans la conversation de chaque poste, sans s'imposer à l'écran.</p>{/if}
    {/if}
  {:else}
    {#each session.chats as c (c.member ?? '*')}
      {@const last = c.lines[c.lines.length - 1]}
      <button type="button" class="conv" onclick={() => openConv(c.member ?? '*')}>
        {#if c.unread}<span class="unr" aria-label="non lu"></span>{/if}
        <span class="grow"><b>{c.station}</b><span class="prev">{last.teacher ? `${author(last.author)} : ` : ''}{last.text}</span></span>
        <small class="mono">{hhmm(last.at_ms)}</small>
      </button>
    {/each}
    {#if talk}
      <button type="button" class="btn ghost" onclick={() => openConv('*')}><Icon name="msg" size={15} />Écrire à toute la séance</button>
      <p class="note">
        {#if lead}Chaque poste a une conversation privée avec vous{session.guests.length ? ' et les consoles jointes' : ''}{:else}Chaque poste a une conversation privée avec {session.teacher} et les consoles jointes ; l'élève voit qui lui écrit{/if} ;
        les élèves ne peuvent pas s'écrire entre eux. Pour écrire à un poste, ouvrez le menu de sa tuile.
      </p>
    {/if}
  {/if}
</section>

<style>
  .psec {
    background: var(--surface); border: 1px solid var(--line); border-radius: 12px; box-shadow: var(--shadow); padding: 10px 12px;
    display: flex; flex-direction: column; gap: 8px; font-size: 14px;
  }
  .psec.hot { border-color: color-mix(in srgb, var(--help) 55%, var(--line)); }
  h3 { margin: 0; font-size: 14.5px; display: flex; align-items: center; gap: 7px; }
  .count { margin-left: auto; font-size: 12.5px; color: var(--muted); font-weight: 400; }
  .hot .count { color: var(--help); font-weight: 700; }
  p { margin: 0; }
  .queue { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 5px; }
  .queue li { display: flex; align-items: center; gap: 8px; border: 1px solid var(--line); border-radius: 9px; padding: 5px 6px 5px 8px; }
  .ord { width: 22px; height: 22px; border-radius: 50%; background: var(--help-soft); color: var(--help); display: inline-flex; align-items: center; justify-content: center; font-size: 12.5px; font-weight: 700; flex: none; }
  .who { flex: 1; min-width: 0; }
  .who small { display: block; color: var(--muted); font-size: 12px; }
  .frame { position: relative; border-radius: 8px; overflow: hidden; background: var(--surface-2); border: 1px solid var(--line); min-height: 90px; touch-action: none; }
  .frame.draw { cursor: crosshair; }
  .frame img { display: block; width: 100%; user-select: none; }
  .wait { display: block; padding: 18px 10px; text-align: center; }
  .zone { position: absolute; border: 2px solid var(--accent); background: color-mix(in srgb, var(--accent) 18%, transparent); pointer-events: none; }
  .warn { color: var(--late); }
  .tools { display: flex; flex-wrap: wrap; gap: 6px; }
  .kv { margin: 0; padding-left: 18px; display: flex; flex-direction: column; gap: 3px; }
  .link { align-self: flex-start; background: none; border: 0; padding: 0; color: var(--accent); text-decoration: underline; cursor: pointer; font-size: 13px; }
  .thread { display: flex; flex-direction: column; gap: 6px; max-height: 300px; overflow: auto; padding: 2px; }
  .bubble { align-self: flex-start; max-width: 88%; background: var(--surface-2); border-radius: 10px 10px 10px 3px; padding: 6px 9px; overflow-wrap: anywhere; }
  .bubble.me { align-self: flex-end; background: var(--accent-soft); border-radius: 10px 10px 3px 10px; }
  .bubble small { display: block; font-size: 11.5px; color: var(--muted); margin-top: 2px; }
  .tag { display: inline-block; font-size: 11px; font-weight: 700; color: var(--accent); margin-right: 5px; }
  .fileref { display: flex; align-items: center; gap: 4px; font-size: 12.5px; color: var(--muted); }
  .inrow { display: flex; gap: 6px; }
  .inrow input { flex: 1; min-width: 0; border: 1px solid var(--line); border-radius: 8px; padding: 6px 9px; background: var(--surface); }
  .conv { display: flex; align-items: center; gap: 8px; border: 1px solid var(--line); background: var(--surface); border-radius: 9px; padding: 6px 9px; cursor: pointer; text-align: left; width: 100%; }
  .conv:hover { border-color: var(--muted); }
  .unr { width: 8px; height: 8px; border-radius: 50%; background: var(--help); flex: none; }
  .grow { flex: 1; min-width: 0; }
  .prev { display: block; font-size: 12.5px; color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .conv small { color: var(--muted); font-size: 12px; }
</style>
