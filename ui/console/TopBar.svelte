<script lang="ts">
  // Barre du haut : espaces Préparer, Séance et Administrer (ESPACE-1), salle choisie
  // (SALLE-1) et conduite de la séance : ouvrir, prolonger, clôturer
  // (SEANCE-1, SEANCE-3, SEANCE-5). La séance d'une autre console dans la
  // salle se rejoint d'ici (MULTI-6) ; la responsable nomme les consoles
  // jointes (MULTI-10). Les alertes de vigilance y ont leur compteur
  // (SENS-15).
  import Icon from '$shared/Icon.svelte';
  import VigilAlerts from './VigilAlerts.svelte';
  import { hhmm, duration } from '$shared/time';
  import { ui, call, toast, hasRight, guest, type DialogKind } from './store.svelte';

  let { show }: { show: (d: DialogKind) => void } = $props();

  const view = $derived(ui.view!);
  const session = $derived(view.session);
  const overdue = $derived(session !== null && ui.now >= session.end_ms);
  const joinable = $derived(view.joinable);
  // Une console jointe ne se nomme pas elle-même.
  const guests = $derived(
    session?.guests
      .map((g) => g.name)
      .filter((n) => !guest() || n !== view.setup?.teacher)
      .join(', ') ?? '',
  );
  // Administrer n'apparaît qu'avec le rôle technicien ou établissement
  // (ESPACE-3).
  const admin = $derived(view.setup?.rights.some((r) => r === 'technician' || r === 'establishment') ?? false);

  function chooseRoom(e: Event) {
    const v = (e.currentTarget as HTMLSelectElement).value;
    if (v === '__new') {
      (e.currentTarget as HTMLSelectElement).value = view.room?.id ?? '';
      show('room-new');
    } else {
      call('select_room', { id: v });
    }
  }

  /** Prolonger de 15 min, avec « Annuler » (SEANCE-3, RETOUR-3). */
  async function extend() {
    if (!session) return;
    const before = session.end_ms;
    const end = Math.min(Math.max(before, Date.now()) + view.limits.extend_step_ms, session.max_end_ms);
    if (end <= before) {
      toast({ text: `La séance ne peut pas aller au-delà de ${hhmm(session.max_end_ms)}`, detail: 'Durée maximale atteinte, prolongations comprises.', warning: true });
      return;
    }
    if (!(await call('set_end', { endMs: end }))) return;
    toast({ text: `Séance prolongée jusqu'à ${hhmm(end)}`, detail: null, warning: false, undo: () => call('set_end', { endMs: before }) });
  }
</script>

<header class="topbar">
  <span class="brand"><span class="mark" aria-hidden="true"></span>Surveo</span>
  <nav class="seg" aria-label="Espaces">
    <button type="button" aria-pressed={ui.space === 'preparer'} onclick={() => (ui.space = 'preparer')}><Icon name="book" size={16} />Préparer</button>
    <button type="button" aria-pressed={ui.space === 'seance'} onclick={() => (ui.space = 'seance')}><Icon name="room" size={16} />Séance</button>
    {#if admin}
      <button type="button" aria-pressed={ui.space === 'administrer'} onclick={() => (ui.space = 'administrer')}><Icon name="gear" size={16} />Administrer</button>
    {/if}
  </nav>
  <label class="room">
    <Icon name="room" />
    <span class="sr">Salle</span>
    <select value={view.room?.id ?? ''} onchange={chooseRoom}>
      {#if !view.room}<option value="">Choisir une salle</option>{/if}
      {#each view.rooms as r (r.id)}
        <option value={r.id}>{r.name}</option>
      {/each}
      <!-- Créer une salle relève du technicien (RECONF-7). -->
      {#if hasRight('technician')}<option value="__new">Nouvelle salle…</option>{/if}
    </select>
  </label>

  <div class="seance">
    {#if session}
      <span class="live" aria-hidden="true"></span>
      <span><b>{session.room_name}</b> · <span class="mono">{hhmm(session.opened_at_ms)} – {hhmm(session.end_ms)}</span></span>
      {#if overdue}
        <span class="late">Heure de fin passée · fin automatique à <span class="mono">{hhmm(session.end_ms + session.margin_ms)}</span></span>
      {:else}
        <span class="note">reste {duration(session.end_ms - ui.now)}</span>
      {/if}
      {#if guest()}
        <span class="note">séance de <b>{session.teacher}</b>{guests ? `, avec ${guests}` : ''}</span>
        <button class="btn" onclick={() => call('leave_session')} title="Ne plus suivre cette séance ; rien ne change sur les postes"><Icon name="back" />Quitter la séance</button>
      {:else}
        {#if guests}<span class="note" title="Consoles jointes à la séance">avec <b>{guests}</b></span>{/if}
        <button class="btn" onclick={extend} title="Repousser l'heure de fin de 15 minutes"><Icon name="clock" />Prolonger</button>
        <button class="btn danger" onclick={() => show('close')}><Icon name="x" />Clôturer</button>
      {/if}
    {:else if joinable}
      <span class="live other" aria-hidden="true"></span>
      <span>Séance de <b>{joinable.teacher}</b> en cours dans cette salle.</span>
      {#if joinable.joining}
        <span class="note">Connexion à la séance…</span>
      {:else if joinable.can_join}
        <button class="btn primary" onclick={() => call('join_session')} title="Observer cette séance et, avec le rôle enseignant, écrire aux élèves"><Icon name="room" />Se joindre à la séance</button>
      {:else if hasRight('teacher') || hasRight('technician')}
        <span class="note">Sa console n'est pas connectée.</span>
      {/if}
    {:else}
      <span class="note">Aucune séance ouverte</span>
      <button class="btn primary" onclick={() => show('open')} disabled={!view.room}><Icon name="clock" />Ouvrir une séance</button>
    {/if}
  </div>

  <span class="spacer"></span>
  <VigilAlerts />
  <span class="who"><b>{view.setup?.teacher}</b> · {view.setup?.etab_name}</span>
</header>

<style>
  .topbar {
    display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; background: var(--surface); border: 1px solid var(--line);
    border-radius: 12px; padding: 8px 12px; box-shadow: var(--shadow);
  }
  .brand { display: flex; align-items: center; gap: 8px; font-weight: 700; font-size: 18px; }
  .mark { width: 22px; height: 22px; border-radius: 6px; background: var(--accent); position: relative; }
  .mark::after { content: ''; position: absolute; inset: 6px 6px 9px 6px; border: 2px solid var(--accent-ink); border-radius: 2px; }
  .seg { display: inline-flex; background: var(--surface-2); border: 1px solid var(--line); border-radius: 9px; padding: 2px; gap: 2px; }
  .seg button {
    border: 0; background: transparent; border-radius: 7px; padding: 5px 10px; display: inline-flex; align-items: center; gap: 6px;
    cursor: pointer; font-weight: 700; color: var(--muted); font-size: 14px;
  }
  .seg button[aria-pressed='true'] { background: var(--surface); color: var(--ink); box-shadow: 0 1px 2px rgba(0, 0, 0, 0.12); }
  .room { display: inline-flex; align-items: center; gap: 6px; color: var(--muted); }
  .room select {
    border: 1px solid var(--line); border-radius: 8px; padding: 5px 8px; background: var(--surface-2); color: var(--ink);
    font-weight: 700;
  }
  .seance { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; font-size: 14px; padding-left: 12px; border-left: 1px solid var(--line); }
  .live { width: 9px; height: 9px; border-radius: 50%; background: var(--ok); }
  .live.other { background: var(--muted); }
  .late { color: var(--late); font-weight: 700; }
  .spacer { flex: 1; }
  .who { font-size: 13px; color: var(--muted); }
  .who b { color: var(--ink); }
</style>
