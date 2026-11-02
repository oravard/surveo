<script lang="ts">
  // Espace Administrer (SPEC.md, ESPACE-1, ESPACE-3) : son contenu suit
  // les rôles de la console (ROLE-3). Technicien : postes de la salle,
  // déploiement et mises à jour (7.2, 7.6). Établissement : journal
  // d'audit (6.7, AUDITC-3).
  import { save } from '@tauri-apps/plugin-dialog';
  import Icon from '$shared/Icon.svelte';
  import { hhmm } from '$shared/time';
  import type { Right } from '$shared/bindings/Right';
  import { ui, call, toast, type DialogKind } from './store.svelte';

  let { show }: { show: (d: DialogKind) => void } = $props();

  const view = $derived(ui.view!);
  const rights = $derived(view.setup!.rights);
  const tech = $derived(rights.includes('technician'));
  const etab = $derived(rights.includes('establishment'));
  const upd = $derived(view.updates);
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
      <p class="note">Version <span class="mono">{view.setup?.version}</span>. Une console qui a créé l'établissement détient les trois rôles.</p>
    </section>

    {#if tech && upd}
      <section class="card">
        <h3><Icon name="up" size={16} />Mises à jour des postes<span class="role">Technicien</span></h3>
        {#if upd.packages.length}
          <p>
            Cette console livre l'agent <span class="mono">{upd.console_version}</span> pour
            {upd.packages.map((p) => p.platform).join(' et ')}, signé par le projet Surveo.
          </p>
        {:else}
          <p>Aucune version des postes n'est livrée avec cette console : les postes se mettent à jour à la main.</p>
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
            <div><button type="button" class="btn primary" disabled={!upd.packages.length} onclick={() => call('approve_update')}>Mettre à jour les postes en {upd.console_version}</button></div>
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
        <div><button type="button" class="btn" disabled={!view.room} onclick={() => show('package')}><Icon name="file" />Paquet d'installation…</button></div>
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
</style>
