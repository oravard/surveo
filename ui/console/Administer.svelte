<script lang="ts">
  // Espace Administrer (SPEC.md, ESPACE-1, ESPACE-3) : son contenu suit
  // les rôles de la console (ROLE-3). Technicien : postes de la salle,
  // déploiement et mises à jour (7.2, 7.6). Établissement : consoles de
  // l'établissement, appairage et retrait (6.5), leur version et leur
  // mise à jour (MAJ-12), repérage des jeux (CLASS-9), détection de
  // harcèlement et de détresse (SENS-12 à SENS-14), journal d'audit (6.7,
  // AUDITC-3).
  import { save } from '@tauri-apps/plugin-dialog';
  import Icon from '$shared/Icon.svelte';
  import { hhmm } from '$shared/time';
  import type { Right } from '$shared/bindings/Right';
  import Dialog from './Dialog.svelte';
  import { ui, call, toast, type DialogKind } from './store.svelte';

  let { show }: { show: (d: DialogKind) => void } = $props();

  const view = $derived(ui.view!);
  const rights = $derived(view.setup!.rights);
  const tech = $derived(rights.includes('technician'));
  const etab = $derived(rights.includes('establishment'));
  const upd = $derived(view.updates);
  // Versions livrées : l'agent aux postes, la console aux consoles jointes
  // (MAJ-7, MAJ-9).
  const agents = $derived(upd?.packages.filter((p) => !p.console) ?? []);
  const consoles = $derived(upd?.packages.filter((p) => p.console) ?? []);
  const cons = $derived(view.consoles);
  const holdsKey = $derived(view.setup!.holds_key);

  // Rôles accordés par le prochain code : enseignant seul par défaut
  // (PAIR-3).
  let grant = $state({ teacher: true, technician: false, establishment: false });
  let revoking: { member: string; name: string } | null = $state(null);
  const left = $derived(cons?.pairing ? Math.max(0, cons.pairing.expires_ms - ui.now) : 0);

  function startPairing() {
    const rights = (Object.keys(grant) as Right[]).filter((r) => grant[r]);
    call('start_pairing', { rights });
  }

  async function revoke() {
    if (revoking && (await call('revoke_console', { member: revoking.member }))) {
      toast({ text: `${revoking.name} est retirée de l'établissement`, detail: 'Les postes ne lui obéissent plus.', warning: false });
    }
    revoking = null;
  }

  /** « 9:41 » restant. */
  function mmss(ms: number): string {
    const s = Math.ceil(ms / 1000);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
  }
  const stations = $derived([...(view.room?.stations ?? [])].sort((a, b) => a.number.localeCompare(b.number)));

  const ROLE: Record<Right, string> = { teacher: 'Enseignant', technician: 'Technicien', establishment: 'Établissement' };

  /** « 14:05 » aujourd'hui, « 31/10 14:05 » avant. */
  function when(ms: number): string {
    const d = new Date(ms);
    const today = new Date().toDateString() === d.toDateString();
    return today ? hhmm(ms) : `${d.toLocaleDateString('fr-FR', { day: '2-digit', month: '2-digit' })} ${hhmm(ms)}`;
  }

  async function exportAudit() {
    const path = await save({ defaultPath: 'journal-audit-surveo.csv', filters: [{ name: 'Tableur (CSV)', extensions: ['csv'] }] });
    if (!path) return;
    if (await call('export_audit', { path })) toast({ text: "Journal d'audit exporté", detail: path, warning: false }, 9000);
  }

  function setGames(on: boolean) {
    if (view.config.games !== on) call('set_etab_games', { on });
  }

  // Détection de harcèlement et de détresse : l'activation se confirme
  // (SENS-12) ; la console responsable reçoit toujours les alertes, les
  // consoles cochées en plus (SENS-14).
  const vigil = $derived(view.vigil);
  let confirmVigil = $state(false);
  const designable = $derived((cons?.consoles ?? []).filter((c) => !c.revoked));

  function setVigil(on: boolean) {
    if (!vigil || vigil.on === on) return;
    if (on) confirmVigil = true;
    else call('set_etab_vigil', { on: false, recipients: [] });
  }

  async function activateVigil() {
    confirmVigil = false;
    if (await call('set_etab_vigil', { on: true, recipients: [] })) {
      toast({ text: 'Détection de harcèlement et de détresse activée', detail: 'Les postes de salle téléchargent le module.', warning: false });
    }
  }

  function designate(member: string, on: boolean) {
    if (!vigil) return;
    const recipients = on ? [...vigil.recipients, member] : vigil.recipients.filter((m) => m !== member);
    call('set_etab_vigil', { on: true, recipients });
  }

  function setAuto(auto: boolean) {
    if (upd && upd.auto !== auto) call('set_update_auto', { auto });
  }
</script>

<div class="space">
  <h2 class="t">Administrer</h2>
  <p class="note">Le contenu de cet espace suit les rôles de cette console.</p>
  <div class="cards">
    <section class="card">
      <h3><Icon name="lock" size={16} />Cette console</h3>
      <p>{view.setup?.teacher} · {view.setup?.etab_name}</p>
      <div class="chips">
        {#each rights as r}<span class="chip">{ROLE[r]}</span>{/each}
      </div>
      <p class="note">
        Version <span class="mono">{view.setup?.version}</span>.
        {view.setup?.hosts_relay ? 'Elle porte le relais de l’établissement.' : 'Elle se joint au relais d’une autre console.'}
        {holdsKey ? 'Elle détient la clé d’établissement.' : ''}
      </p>
      <!-- Configuration de l'établissement : salles, plans, listes communes, repérage des jeux, détection de harcèlement et de détresse (RECONF-6, CLASS-9, SENS-12). -->
      <p class="note">
        {#if view.config.held_here}
          Elle tient la configuration de l’établissement (salles, plans, listes communes, repérage des jeux, détection de harcèlement et de détresse), version <span class="mono">{view.config.serial}</span>.
        {:else if view.config.serial}
          Configuration de l’établissement reçue du relais, version <span class="mono">{view.config.serial}</span>.
        {:else}
          Configuration de l’établissement pas encore reçue.
        {/if}
      </p>
    </section>

    {#if etab && cons}
      <section class="card wide">
        <h3><Icon name="lock" size={16} />Consoles de l'établissement<span class="role">Établissement</span></h3>
        <table>
          <thead><tr><th>Console</th><th>Rôles</th><th>Appairée</th><th>Version</th><th>État</th><th></th></tr></thead>
          <tbody>
            {#each cons.consoles as c (c.member)}
              <tr class:off={c.revoked || !c.connected}>
                <td>{c.name}{c.me ? ' (cette console)' : ''}</td>
                <td>{c.rights.map((r) => ROLE[r]).join(', ') || '—'}</td>
                <td class="mono">{c.paired_at_ms ? when(c.paired_at_ms) : '—'}</td>
                <td>
                  <span class="mono">{c.version ?? '—'}</span>
                  {#if c.update}<small class="upd" class:warn={c.update_warning}>{c.update}</small>{/if}
                </td>
                <td class:warn={c.revoked}>{c.revoked ? 'Retirée' : c.connected ? 'Connectée' : 'Non connectée'}</td>
                <td class="act">
                  {#if holdsKey && !c.me && !c.revoked}
                    <button type="button" class="btn ghost" onclick={() => (revoking = { member: c.member, name: c.name })}>Retirer…</button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if !holdsKey}
          <p class="note">Cette console ne détient pas la clé d'établissement : elle ne peut ni appairer ni retirer une console.</p>
        {:else if cons.pairing}
          <div class="pairing">
            <p>Saisissez ce code sur la nouvelle console, dans « Rejoindre un établissement » :</p>
            <p class="mono pcode">{cons.pairing.code}</p>
            <p class="note">
              Rôles accordés : {cons.pairing.rights.map((r) => ROLE[r]).join(', ')}. Valable encore <span class="mono">{mmss(left)}</span>, pour une seule console.
              {#if cons.pairing.addresses.length}Adresse du relais, si la console ne le trouve pas : {#each cons.pairing.addresses as a, i}<span class="mono">{a}</span>{i < cons.pairing.addresses.length - 1 ? ', ' : ''}{/each}.{/if}
            </p>
            {#if cons.pairing.failures}<p class="warn">{cons.pairing.failures} saisie{cons.pairing.failures > 1 ? 's' : ''} erronée{cons.pairing.failures > 1 ? 's' : ''} : le code est annulé à la troisième.</p>{/if}
            <div><button type="button" class="btn" onclick={() => call('cancel_pairing')}>Annuler le code</button></div>
          </div>
        {:else}
          <fieldset class="grant">
            <legend>Rôles qu'accordera le code</legend>
            <label><input type="checkbox" bind:checked={grant.teacher} />Enseignant</label>
            <label><input type="checkbox" bind:checked={grant.technician} />Technicien</label>
            <label><input type="checkbox" bind:checked={grant.establishment} />Établissement</label>
          </fieldset>
          {#if grant.establishment}<p class="warn">Le rôle établissement remet aussi la clé d'établissement à la nouvelle console : elle pourra appairer et retirer à son tour.</p>{/if}
          <div><button type="button" class="btn primary" disabled={!grant.teacher && !grant.technician && !grant.establishment} onclick={startPairing}><Icon name="plus" />Appairer une console…</button></div>
        {/if}
      </section>
    {/if}

    {#if tech && upd}
      <section class="card">
        <h3><Icon name="up" size={16} />Mises à jour des postes<span class="role">Technicien</span></h3>
        {#if agents.length}
          <p>
            Cette console livre l'agent <span class="mono">{upd.console_version}</span> pour
            {agents.map((p) => p.platform).join(' et ')}, signé par le projet Surveo.
          </p>
        {:else if !view.setup!.hosts_relay}
          <p>Les postes reçoivent leur version de la console qui porte le relais.</p>
        {:else}
          <p>Aucune version des postes n'est livrée avec cette console : les postes se mettent à jour à la main.</p>
        {/if}
        {#if consoles.length}
          <p>
            Elle livre aussi la console <span class="mono">{upd.console_version}</span> pour
            {consoles.map((p) => p.platform).join(' et ')} aux consoles jointes, qui la suivent toujours, même versions figées.
          </p>
        {/if}
        {#each upd.problems as p}<p class="warn">Version écartée : {p}</p>{/each}
        <div class="choices" role="radiogroup" aria-label="Mises à jour des postes">
          <label class="radio">
            <input type="radio" name="maj" checked={upd.auto} onchange={() => setAuto(true)} />
            <span>Automatiques<small>Chaque poste plus ancien que la console se met à jour dès qu'il est hors séance.</small></span>
          </label>
          <label class="radio">
            <input type="radio" name="maj" checked={!upd.auto} onchange={() => setAuto(false)} />
            <span>Figées<small>Les postes gardent leur version tant que vous ne décidez pas de les mettre à jour.</small></span>
          </label>
        </div>
        {#if !upd.auto}
          {#if upd.approved}
            <p class="note">Mise à jour en <span class="mono">{upd.console_version}</span> décidée : les postes allumés la reçoivent hors séance, les autres à leur retour.</p>
          {:else}
            <div><button type="button" class="btn primary" disabled={!agents.length} onclick={() => call('approve_update')}>Mettre à jour les postes en {upd.console_version}</button></div>
          {/if}
        {/if}
        <p class="mono sum">{upd.online} allumé{upd.online > 1 ? 's' : ''} · {upd.to_update} à mettre à jour · {upd.in_progress} en cours</p>
        <p class="note">Une mise à jour ne s'installe jamais pendant une séance : elle attend sa fin. Un poste trop ancien ne rejoint plus les séances avant d'être à jour.</p>
      </section>

      <section class="card wide">
        <h3><Icon name="room" size={16} />Postes de {view.room?.name ?? 'la salle'}<span class="role">Technicien</span></h3>
        {#if stations.length}
          <table>
            <thead><tr><th>Poste</th><th>Nom</th><th>Système</th><th>Agent</th><th>Mise à jour</th></tr></thead>
            <tbody>
              {#each stations as s (s.member)}
                <tr class:off={s.state === 'off'}>
                  <td class="mono">{s.number}</td>
                  <td>{s.label}</td>
                  <td>{s.os ?? '—'}{s.mode === 'sans_admin' ? ' · sans droits d’administration' : ''}</td>
                  <td class="mono">{s.version ?? '—'}</td>
                  <td class:warn={s.update_warning}>{s.state === 'off' ? 'Éteint' : (s.update ?? 'À jour')}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {:else}
          <p class="note">Aucun poste dans cette salle pour l'instant.</p>
        {/if}
        {#if holdsKey}
          <div><button type="button" class="btn" disabled={!view.room} onclick={() => show('package')}><Icon name="file" />Paquet d'installation…</button></div>
        {:else}
          <p class="note">Les paquets d'installation se préparent sur une console qui détient la clé d'établissement.</p>
        {/if}
      </section>
    {/if}

    {#if etab}
      <section class="card">
        <h3><Icon name="game" size={16} />Repérage des jeux<span class="role">Établissement</span></h3>
        <p>Pendant les séances, les tuiles signalent les postes où un jeu semble ouvert, d'après la fenêtre au premier plan, les applications ouvertes et les sites vus par le filtrage.</p>
        <div class="choices" role="radiogroup" aria-label="Repérage des jeux">
          <label class="radio">
            <input type="radio" name="jeux" checked={view.config.games} onchange={() => setGames(true)} />
            <span>Actif<small>Chaque enseignant peut le couper pour sa séance. Il n'a jamais lieu pendant un examen.</small></span>
          </label>
          <label class="radio">
            <input type="radio" name="jeux" checked={!view.config.games} onchange={() => setGames(false)} />
            <span>Désactivé<small>Les postes n'analysent rien, dans aucune salle.</small></span>
          </label>
        </div>
        <p class="note">Seule une indication sort du poste, avec le nom de l'application : jamais le titre d'une fenêtre ni l'adresse d'un site. L'élève voit que le repérage a lieu.</p>
      </section>
    {/if}
    {#if etab && vigil}
      <section class="card">
        <h3><Icon name="shield" size={16} />Détection de harcèlement et de détresse<span class="role">Établissement</span></h3>
        <p>Pendant les séances, les postes de salle analysent ce que les élèves écrivent, sur le poste même. Seule une alerte en sort, avec un niveau et un motif : jamais le texte.</p>
        <p class="warn">Modèle en essai : il signale encore souvent des phrases ordinaires.</p>
        <!-- Rendu de nouveau quand la confirmation se ferme : « Annuler » remet le choix en place. -->
        {#key confirmVigil}
        <div class="choices" role="radiogroup" aria-label="Détection de harcèlement et de détresse">
          <label class="radio">
            <input type="radio" name="vigil" checked={!vigil.on} onchange={() => setVigil(false)} />
            <span>Désactivée<small>Rien n'est analysé ; le module est effacé des postes.</small></span>
          </label>
          <label class="radio">
            <input type="radio" name="vigil" checked={vigil.on} onchange={() => setVigil(true)} />
            <span>Activée<small>Jamais pendant un examen, ni sur un poste personnel. L'élève en est informé à chaque séance.</small></span>
          </label>
        </div>
        {/key}
        {#if vigil.on}
          <fieldset class="grant">
            <legend>Reçoivent les alertes</legend>
            <label><input type="checkbox" checked disabled />La console responsable de la séance</label>
            {#each designable as c (c.member)}
              <label><input type="checkbox" checked={vigil.recipients.includes(c.member)} onchange={(e) => designate(c.member, (e.currentTarget as HTMLInputElement).checked)} />{c.name}{c.me ? ' (cette console)' : ''}</label>
            {/each}
          </fieldset>
          <p class="note">
            Module prêt sur <span class="mono">{vigil.ready}</span> poste{vigil.ready > 1 ? 's' : ''} de salle connecté{vigil.ready > 1 ? 's' : ''} sur <span class="mono">{vigil.online}</span>{vigil.downloading ? `, ${vigil.downloading} en téléchargement` : ''}.
          </p>
          {#each vigil.failed as f}<p class="note warn">{f}</p>{/each}
        {/if}
        {#if vigil.module}
          <p class="note">Module livré avec cette console : {vigil.module}.</p>
        {:else if vigil.problem}
          <p class="note warn">Module écarté : {vigil.problem}</p>
        {:else if view.config.held_here}
          <p class="note warn">Cette console n'a pas le module : installez-la depuis l'archive complète de Surveo.</p>
        {/if}
      </section>
    {/if}
    {#if etab && view.audit}
      <section class="card wide">
        <h3><Icon name="list" size={16} />Journal d'audit<span class="role">Établissement</span></h3>
        <p class="note">Qui a fait quoi, quand, sur quoi : jamais le contenu des échanges ni des travaux.</p>
        <div class="audit">
          {#each view.audit as a}
            <div><span class="mono at">{when(a.at_ms)}</span><span><b>{a.who}</b> · {a.action} · {a.target}{a.room && a.room !== a.target ? ` (${a.room})` : ''}</span></div>
          {:else}
            <p class="note">Rien n'est encore consigné.</p>
          {/each}
        </div>
        <div><button type="button" class="btn ghost" onclick={exportAudit}>Exporter…</button></div>
      </section>
    {/if}
  </div>
</div>

{#if confirmVigil}
  <Dialog title="Activer la détection de harcèlement et de détresse ?" onclose={() => (confirmVigil = false)}>
    <p>Les postes analyseront ce que les élèves écrivent pendant les séances. Ce traitement suppose une analyse d'impact (AIPD) et l'information des élèves, par exemple dans la charte informatique.</p>
    <div class="row">
      <button type="button" class="btn ghost" onclick={() => (confirmVigil = false)}>Annuler</button>
      <button type="button" class="btn primary" onclick={activateVigil}>Activer</button>
    </div>
  </Dialog>
{/if}

{#if revoking}
  <Dialog title="Retirer {revoking.name} de l'établissement ?" onclose={() => (revoking = null)}>
    <p>La console est déconnectée tout de suite, puis refusée : les postes n'exécutent plus ses demandes. Le retrait est consigné au journal d'audit.</p>
    <div class="row">
      <button type="button" class="btn ghost" onclick={() => (revoking = null)}>Annuler</button>
      <button type="button" class="btn primary" onclick={revoke}>Retirer</button>
    </div>
  </Dialog>
{/if}

<style>
  .space {
    flex: 1; min-height: 0; overflow: auto; background: var(--surface); border: 1px solid var(--line); border-radius: 12px;
    box-shadow: var(--shadow); padding: 16px 18px; display: flex; flex-direction: column; gap: 10px;
  }
  .t { margin: 0; font-size: 19px; }
  .space > .note { margin: -6px 0 0; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(330px, 1fr)); gap: 12px; align-items: start; }
  .card { border: 1px solid var(--line); border-radius: 12px; padding: 14px; display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .card.wide { grid-column: 1 / -1; }
  .card h3 { margin: 0; font-size: 15.5px; display: flex; align-items: center; gap: 8px; }
  .card p { margin: 0; font-size: 14px; }
  .role { margin-left: auto; font-size: 12px; font-weight: 700; color: var(--muted); border: 1px solid var(--line); border-radius: 99px; padding: 1px 8px; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  .chip { font-size: 13px; font-weight: 700; background: var(--accent-soft); color: var(--accent); border-radius: 99px; padding: 2px 10px; }
  .warn { color: var(--late); }
  .upd { display: block; font-size: 12.5px; color: var(--muted); }
  .upd.warn { color: var(--late); }
  .sum { font-size: 13px; }
  .choices { display: flex; flex-direction: column; gap: 6px; }
  .radio { display: flex; align-items: flex-start; gap: 8px; padding: 7px 9px; border: 1px solid var(--line); border-radius: 9px; cursor: pointer; font-size: 14px; }
  .radio input { margin-top: 3px; accent-color: var(--accent); }
  .radio small { display: block; color: var(--muted); font-size: 12.5px; }
  table { border-collapse: collapse; font-size: 14px; width: 100%; }
  th { text-align: left; font-size: 12.5px; color: var(--muted); font-weight: 700; padding: 4px 8px; border-bottom: 1px solid var(--line); }
  td { padding: 5px 8px; border-bottom: 1px solid var(--line); vertical-align: top; }
  tr.off td { color: var(--muted); }
  .audit { display: flex; flex-direction: column; max-height: 360px; overflow: auto; font-size: 14px; }
  .audit > div { display: grid; grid-template-columns: 92px minmax(0, 1fr); gap: 10px; padding: 5px 0; border-bottom: 1px solid var(--line); }
  .at { color: var(--muted); font-size: 13px; }
  td.act { text-align: right; padding: 2px 4px; }
  .pairing { display: flex; flex-direction: column; gap: 8px; border: 1px solid var(--accent); background: var(--accent-soft); border-radius: 10px; padding: 12px; }
  .pcode { font-size: 30px; font-weight: 700; letter-spacing: 0.12em; color: var(--accent); }
  .grant { border: 1px solid var(--line); border-radius: 9px; padding: 8px 12px; display: flex; gap: 16px; flex-wrap: wrap; font-size: 14px; margin: 0; }
  .grant legend { color: var(--muted); font-size: 12.5px; padding: 0 4px; }
  .grant label { display: inline-flex; align-items: center; gap: 6px; cursor: pointer; }
  .grant input { accent-color: var(--accent); }
</style>
