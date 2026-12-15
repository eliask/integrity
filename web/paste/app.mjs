/**
 * Pure ESM UI controller for the Integrity Paste & Terminal Evidence Explorer.
 *
 * Zero external dependencies, zero bundlers, zero CDNs, zero innerHTML,
 * and zero browser storage or automatic URL persistence.
 */

import {
  buildCellDisclosureViewModel,
  filterMatrixRows,
  formatTrialRate,
  lookupSpecimenPasteRelevance,
  summarizeMatrixTotals,
  validatePasteSummary,
} from "./evidence.mjs";

function el(doc, tag, props = {}, ...children) {
  const node = doc.createElement(tag);
  for (const [key, val] of Object.entries(props)) {
    if (val === undefined || val === null) continue;
    if (key === "className") {
      node.className = val;
    } else if (key === "textContent") {
      node.textContent = val;
    } else if (key === "hidden" || key === "disabled" || key === "selected") {
      node[key] = Boolean(val);
    } else if (key === "attributes" && typeof val === "object") {
      for (const [ak, av] of Object.entries(val)) {
        node.setAttribute(ak, String(av));
      }
    } else if (key === "onclick") {
      node.addEventListener("click", val);
    } else {
      node[key] = val;
    }
  }
  for (const child of children.flat()) {
    if (child === undefined || child === null) continue;
    node.appendChild(typeof child === "string" ? doc.createTextNode(child) : child);
  }
  return node;
}

function makeStatusBadge(doc, status, label) {
  return el(doc, "span", {
    className: `badge status-${status}`,
    textContent: label ?? status,
  });
}

export class PasteExplorerApp {
  constructor({
    doc = globalThis.document,
    dataUrl = "./data/summary.json",
    fetchImpl = globalThis.fetch ? globalThis.fetch.bind(globalThis) : null,
  } = {}) {
    this.doc = doc;
    this.dataUrl = dataUrl;
    this.fetchImpl = fetchImpl;

    this.summary = null;
    this.requirementsByCase = new Map();
    this.activeTab = "conformance";
    this.selectedMatrixName = "routes";
    this.caseQuery = "";
    this.routeFilter = "all";
    this.statusFilter = "all";
    this.selectedCell = null; // { caseId, route }
    this.editLineShellFilter = "all";

    this.dom = this.#bindDom();
  }

  #bindDom() {
    const g = (id) => this.doc.getElementById(id);
    return {
      summaryStatusBadge: g("summary-status-badge"),
      provenanceMetaLine: g("provenance-meta-line"),
      globalAlertBar: g("global-alert-bar"),
      tabConformance: g("tab-conformance"),
      tabEditline: g("tab-editline"),
      tabTerminals: g("tab-terminals"),
      tabReports: g("tab-reports"),
      panelConformance: g("panel-conformance"),
      panelEditline: g("panel-editline"),
      panelTerminals: g("panel-terminals"),
      panelReports: g("panel-reports"),
      selMatrix: g("sel-matrix"),
      inpCaseSearch: g("inp-case-search"),
      selRouteFilter: g("sel-route-filter"),
      selStatusFilter: g("sel-status-filter"),
      btnResetFilters: g("btn-reset-filters"),
      matrixTotalsBar: g("matrix-totals-bar"),
      matrixTableHost: g("matrix-table-host"),
      cellDisclosurePanel: g("cell-disclosure-panel"),
      inpSpecimenProbe: g("inp-specimen-probe"),
      selProbeMode: g("sel-probe-mode"),
      btnProbeLookup: g("btn-probe-lookup"),
      specimenProbeOutput: g("specimen-probe-output"),
      editlineDirectNote: g("editline-direct-note"),
      selEditlineShell: g("sel-editline-shell"),
      editlineTablesHost: g("editline-tables-host"),
      terminalsProvenanceNote: g("terminals-provenance-note"),
      terminalsDefaultsHost: g("terminals-defaults-host"),
      terminalsComparisonsHost: g("terminals-comparisons-host"),
      terminalsTrialsHost: g("terminals-trials-host"),
      shellsEditorsHost: g("shells-editors-host"),
      shellsSignalsHost: g("shells-signals-host"),
      shellsGuardsHost: g("shells-guards-host"),
      shellsTimingHost: g("shells-timing-host"),
      reportsTrackerHost: g("reports-tracker-host"),
      provenanceSourcesHost: g("provenance-sources-host"),
    };
  }

  #wireEvents() {
    const tabMap = [
      ["conformance", this.dom.tabConformance],
      ["editline", this.dom.tabEditline],
      ["terminals", this.dom.tabTerminals],
      ["reports", this.dom.tabReports],
    ];
    for (const [name, btn] of tabMap) {
      btn?.addEventListener("click", () => this.switchTab(name));
    }

    this.dom.selMatrix?.addEventListener("change", () => {
      this.selectedMatrixName = this.dom.selMatrix.value;
      this.routeFilter = "all";
      this.selectedCell = null;
      this.#populateRouteFilter();
      this.renderConformance();
    });

    this.dom.inpCaseSearch?.addEventListener("input", () => {
      this.caseQuery = this.dom.inpCaseSearch.value;
      this.renderConformance();
    });

    this.dom.selRouteFilter?.addEventListener("change", () => {
      this.routeFilter = this.dom.selRouteFilter.value;
      this.renderConformance();
    });

    this.dom.selStatusFilter?.addEventListener("change", () => {
      this.statusFilter = this.dom.selStatusFilter.value;
      this.renderConformance();
    });

    this.dom.btnResetFilters?.addEventListener("click", () => {
      this.caseQuery = "";
      this.routeFilter = "all";
      this.statusFilter = "all";
      if (this.dom.inpCaseSearch) this.dom.inpCaseSearch.value = "";
      if (this.dom.selRouteFilter) this.dom.selRouteFilter.value = "all";
      if (this.dom.selStatusFilter) this.dom.selStatusFilter.value = "all";
      this.renderConformance();
    });

    this.dom.btnProbeLookup?.addEventListener("click", () => {
      this.#runSpecimenProbe();
    });

    this.dom.selEditlineShell?.addEventListener("change", () => {
      this.editLineShellFilter = this.dom.selEditlineShell.value;
      this.renderEditLine();
    });
  }

  async init() {
    this.#wireEvents();
    try {
      if (typeof this.fetchImpl !== "function") {
        throw new Error("No fetch implementation available to load paste evidence summary");
      }
      const response = await this.fetchImpl(this.dataUrl);
      if (!response || !response.ok) {
        const status = response ? `${response.status} ${response.statusText ?? ""}`.trim() : "no response";
        throw new Error(`Failed to fetch ${this.dataUrl}: ${status}`);
      }
      const raw = await response.json();
      this.loadSummary(raw);
      return { ok: true, summary: this.summary };
    } catch (err) {
      const msg = err?.message ?? String(err);
      this.#showFatalError(`Paste summary validation/load failed: ${msg}`);
      return { ok: false, error: msg };
    }
  }

  loadSummary(rawSummary) {
    const validated = validatePasteSummary(rawSummary);
    this.summary = validated;
    this.requirementsByCase = new Map(
      validated.conformance.requirements.map((r) => [r.case, r]),
    );

    if (this.dom.globalAlertBar) {
      this.dom.globalAlertBar.hidden = true;
      this.dom.globalAlertBar.textContent = "";
      this.dom.globalAlertBar.classList.remove("is-error");
    }
    if (this.dom.summaryStatusBadge) {
      this.dom.summaryStatusBadge.textContent = `Verified (${validated.schema})`;
      this.dom.summaryStatusBadge.classList.remove("is-error");
      this.dom.summaryStatusBadge.classList.add("is-ok");
    }
    if (this.dom.provenanceMetaLine) {
      this.dom.provenanceMetaLine.textContent =
        `${validated.generated_from.length} source files | ${validated.conformance.requirements.length} cases | ${validated.reports.length} reports`;
    }

    if (this.dom.selMatrix) {
      this.dom.selMatrix.replaceChildren(
        ...validated.conformance.matrices.map((m) =>
          el(this.doc, "option", { value: m.name, textContent: `${m.name} (${m.rows.length} cases x ${m.columns.length} routes)` }),
        ),
      );
      const hasRoutes = validated.conformance.matrices.some((m) => m.name === "routes");
      this.selectedMatrixName = hasRoutes ? "routes" : validated.conformance.matrices[0].name;
      this.dom.selMatrix.value = this.selectedMatrixName;
    }

    this.#populateRouteFilter();
    this.renderConformance();
    this.renderEditLine();
    this.renderTerminalsAndShells();
    this.renderReportsAndProvenance();
  }

  #showFatalError(message) {
    if (this.dom.globalAlertBar) {
      this.dom.globalAlertBar.textContent = message;
      this.dom.globalAlertBar.hidden = false;
      this.dom.globalAlertBar.classList.add("is-error");
    }
    if (this.dom.summaryStatusBadge) {
      this.dom.summaryStatusBadge.textContent = "Unavailable (fail-closed)";
      this.dom.summaryStatusBadge.classList.remove("is-ok");
      this.dom.summaryStatusBadge.classList.add("is-error");
    }
  }

  switchTab(tab) {
    this.activeTab = tab;
    const map = {
      conformance: [this.dom.tabConformance, this.dom.panelConformance],
      editline: [this.dom.tabEditline, this.dom.panelEditline],
      terminals: [this.dom.tabTerminals, this.dom.panelTerminals],
      reports: [this.dom.tabReports, this.dom.panelReports],
    };
    for (const [key, [btn, panel]] of Object.entries(map)) {
      const active = key === tab;
      if (btn) {
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-selected", String(active));
      }
      if (panel) {
        panel.hidden = !active;
      }
    }
  }

  #currentMatrix() {
    return (
      this.summary?.conformance.matrices.find((m) => m.name === this.selectedMatrixName) ??
      this.summary?.conformance.matrices[0] ??
      null
    );
  }

  #populateRouteFilter() {
    if (!this.dom.selRouteFilter) return;
    const matrix = this.#currentMatrix();
    const opts = [el(this.doc, "option", { value: "all", textContent: "all routes" })];
    if (matrix) {
      for (const col of matrix.columns) {
        opts.push(el(this.doc, "option", { value: col.route, textContent: `${col.label} (${col.route})` }));
      }
    }
    this.dom.selRouteFilter.replaceChildren(...opts);
    this.dom.selRouteFilter.value = this.routeFilter;
  }

  selectCell(caseId, route) {
    this.selectedCell = { caseId, route };
    this.renderConformance();
  }

  renderConformance() {
    const matrix = this.#currentMatrix();
    if (!matrix) return;

    const filtered = filterMatrixRows(matrix, {
      caseQuery: this.caseQuery,
      routeFilter: this.routeFilter,
      statusFilter: this.statusFilter,
      requirementsByCase: this.requirementsByCase,
    });
    const totals = summarizeMatrixTotals(filtered);

    if (this.dom.matrixTotalsBar) {
      this.dom.matrixTotalsBar.replaceChildren(
        el(this.doc, "strong", { textContent: `${filtered.rows.length}/${matrix.rows.length} cases` }),
        makeStatusBadge(this.doc, "pass", `Pass: ${totals.pass}`),
        makeStatusBadge(this.doc, "fail", `Fail: ${totals.fail}`),
        makeStatusBadge(this.doc, "mixed", `Mixed: ${totals.mixed}`),
        makeStatusBadge(this.doc, "refused", `Refused: ${totals.refused}`),
        makeStatusBadge(this.doc, "inconclusive", `Inconclusive: ${totals.inconclusive}`),
        makeStatusBadge(this.doc, "unmeasured", `Unmeasured: ${totals.unmeasured}`),
        makeStatusBadge(this.doc, "na", `n/a: ${totals.na}`),
        makeStatusBadge(this.doc, "invalid", `Invalid: ${totals.invalid}`),
        el(this.doc, "span", {
          className: "mono-meta",
          textContent: `Attempts: ${totals.attemptsTotal} (${totals.judgedTotal} judged) | Rerun-replaced cells: ${totals.rerunCells}`,
        }),
      );
    }

    if (this.dom.matrixTableHost) {
      if (filtered.rows.length === 0 || filtered.columns.length === 0) {
        this.dom.matrixTableHost.replaceChildren(
          el(this.doc, "p", {
            className: "muted-note",
            textContent: "No matrix cells match the current case, route, and status filters.",
          }),
        );
      } else {
        const thead = el(
          this.doc,
          "thead",
          {},
          el(
            this.doc,
            "tr",
            {},
            el(this.doc, "th", { textContent: "Case" }),
            ...filtered.columns.map((col) =>
              el(this.doc, "th", { textContent: col.label, attributes: { title: col.route } }),
            ),
          ),
        );

        const tbody = el(
          this.doc,
          "tbody",
          {},
          ...filtered.rows.map((row) =>
            el(
              this.doc,
              "tr",
              {},
              el(
                this.doc,
                "td",
                {},
                el(this.doc, "button", {
                  type: "button",
                  className: "case-btn",
                  textContent: row.case,
                  onclick: () => this.selectCell(row.case, filtered.columns[0].route),
                }),
              ),
              ...filtered.columns.map((col) => {
                const cell = row.cells[col.route];
                const isSelected =
                  this.selectedCell?.caseId === row.case && this.selectedCell?.route === col.route;
                return el(
                  this.doc,
                  "td",
                  {},
                  el(this.doc, "button", {
                    type: "button",
                    className: `cell-btn status-${cell.status}${isSelected ? " is-selected" : ""}`,
                    textContent: cell.rerun_file ? `${cell.outcome} [rerun]` : cell.outcome,
                    attributes: {
                      "aria-pressed": String(Boolean(isSelected)),
                      "data-case": row.case,
                      "data-route": col.route,
                    },
                    onclick: () => this.selectCell(row.case, col.route),
                  }),
                );
              }),
            ),
          ),
        );

        this.dom.matrixTableHost.replaceChildren(
          el(this.doc, "table", { className: "data-table" }, thead, tbody),
        );
      }
    }

    this.#renderCellDisclosure(filtered);
  }

  #renderCellDisclosure(filteredMatrix) {
    if (!this.dom.cellDisclosurePanel) return;
    const matrix = this.#currentMatrix();
    let target = this.selectedCell;

    if (!target && filteredMatrix.rows.length > 0 && filteredMatrix.columns.length > 0) {
      target = {
        caseId: filteredMatrix.rows[0].case,
        route: filteredMatrix.columns[0].route,
      };
    }

    if (!target || !matrix) {
      this.dom.cellDisclosurePanel.replaceChildren(
        el(this.doc, "h2", { textContent: "Cell & Requirement Disclosure" }),
        el(this.doc, "p", { className: "muted-note", textContent: "No matching cell selected." }),
      );
      return;
    }

    const row = matrix.rows.find((r) => r.case === target.caseId);
    const cell = row?.cells?.[target.route] ?? null;
    const req = this.requirementsByCase.get(target.caseId) ?? null;
    const vm = buildCellDisclosureViewModel(cell, req);

    const dl = el(
      this.doc,
      "dl",
      { className: "disclosure-kv" },
      el(this.doc, "dt", { textContent: "Case / Route" }),
      el(this.doc, "dd", { className: "mono", textContent: `${target.caseId} @ ${target.route}` }),
      el(this.doc, "dt", { textContent: "Status" }),
      el(this.doc, "dd", {}, makeStatusBadge(this.doc, vm.status, `${vm.status}: ${vm.outcome}`)),
      el(this.doc, "dt", { textContent: "Denominator" }),
      el(this.doc, "dd", { className: "mono", textContent: `${vm.denominatorLabel} (${vm.totalAttempts} total attempts)` }),
      el(this.doc, "dt", { textContent: "Breakdown" }),
      el(this.doc, "dd", {
        className: "mono",
        textContent: `pass=${vm.counts.pass}, fail=${vm.counts.fail}, refused=${vm.counts.refused}, inconclusive=${vm.counts.inconclusive}, invalid=${vm.counts.invalid}, n/a=${vm.counts.na}`,
      }),
      el(this.doc, "dt", { textContent: "Rerun" }),
      el(this.doc, "dd", { textContent: vm.rerunDisclosure }),
      el(this.doc, "dt", { textContent: "Sources" }),
      el(this.doc, "dd", { className: "mono", textContent: vm.sourceFiles.join(", ") || "none" }),
      el(this.doc, "dt", { textContent: "Classification" }),
      el(this.doc, "dd", { textContent: req ? `${vm.kind} | ${vm.strength} | source: ${vm.sourceBasis}` : "unavailable" }),
      el(this.doc, "dt", { textContent: "Requirement" }),
      el(this.doc, "dd", { textContent: vm.requirementText ?? "No requirement text recorded." }),
      el(this.doc, "dt", { textContent: "Trial Scope" }),
      el(this.doc, "dd", { textContent: vm.trialScope }),
    );

    this.dom.cellDisclosurePanel.replaceChildren(
      el(this.doc, "h2", { textContent: "Cell & Requirement Disclosure" }),
      el(this.doc, "p", { className: "notice-banner", textContent: vm.honestExplanation }),
      dl,
    );
  }

  #runSpecimenProbe() {
    if (!this.dom.specimenProbeOutput) return;
    const raw = this.dom.inpSpecimenProbe?.value ?? "";
    const mode = this.dom.selProbeMode?.value ?? "hex";
    const result = lookupSpecimenPasteRelevance(raw, mode, this.summary);
    if (!result.ok) {
      this.dom.specimenProbeOutput.replaceChildren(
        el(this.doc, "p", { className: "alert-bar is-error", textContent: result.error }),
      );
      return;
    }

    const nodes = [
      el(this.doc, "p", {
        className: "mono-meta",
        textContent: `Bytes: ${result.byteLength} | Valid UTF-8: ${result.validUtf8} | Measured for arbitrary route: false`,
      }),
      el(this.doc, "p", { className: "notice-banner", textContent: result.disclosure }),
    ];
    if (result.signals.length > 0) {
      nodes.push(
        el(
          this.doc,
          "ul",
          {},
          ...result.signals.map((sig) => el(this.doc, "li", { textContent: sig })),
        ),
      );
    }
    if (result.matches.length > 0) {
      nodes.push(
        el(
          this.doc,
          "div",
          { className: "totals-bar" },
          el(this.doc, "strong", { textContent: "Related recorded cases:" }),
          ...result.matches.map((m) =>
            el(this.doc, "button", {
              type: "button",
              className: "btn btn-sm mono",
              textContent: m.case,
              attributes: { title: m.requirement ?? "" },
              onclick: () => {
                this.caseQuery = m.case;
                if (this.dom.inpCaseSearch) this.dom.inpCaseSearch.value = m.case;
                this.renderConformance();
              },
            }),
          ),
        ),
      );
    }
    this.dom.specimenProbeOutput.replaceChildren(...nodes);
  }

  renderEditLine() {
    if (!this.summary) return;
    const elData = this.summary.conformance.edit_line;
    if (this.dom.editlineDirectNote) {
      this.dom.editlineDirectNote.textContent = elData.direct_note;
    }
    if (!this.dom.editlineTablesHost) return;

    const shellsToRender =
      this.editLineShellFilter === "all"
        ? [
            ["bash", "Bash 5.3.9"],
            ["zsh", "zsh 5.9"],
          ]
        : [[this.editLineShellFilter, this.editLineShellFilter === "bash" ? "Bash 5.3.9" : "zsh 5.9"]];

    const cards = shellsToRender.map(([shellKey, shellLabel]) => {
      const cells = elData[shellKey];
      const byKey = new Map(cells.map((c) => [`${c.route}::${c.sample}`, c]));

      const thead = el(
        this.doc,
        "thead",
        {},
        el(
          this.doc,
          "tr",
          {},
          el(this.doc, "th", { textContent: "Route" }),
          ...elData.samples.map((s) => el(this.doc, "th", { textContent: s })),
        ),
      );

      const tbody = el(
        this.doc,
        "tbody",
        {},
        ...elData.routes.map((r) =>
          el(
            this.doc,
            "tr",
            {},
            el(this.doc, "th", { textContent: r.label, attributes: { scope: "row" } }),
            ...elData.samples.map((s) => {
              const c = byKey.get(`${r.route}::${s}`);
              return el(
                this.doc,
                "td",
                {},
                c
                  ? makeStatusBadge(this.doc, c.status, `${c.summary} (${c.total_attempts})`)
                  : makeStatusBadge(this.doc, "unmeasured", "unmeasured"),
              );
            }),
          ),
        ),
      );

      return el(
        this.doc,
        "section",
        { className: "data-card" },
        el(this.doc, "h2", { textContent: `${shellLabel} — Edit-Line Display Verdicts` }),
        el(this.doc, "div", { className: "table-scroll" }, el(this.doc, "table", { className: "data-table" }, thead, tbody)),
      );
    });

    this.dom.editlineTablesHost.replaceChildren(...cards);
  }

  renderTerminalsAndShells() {
    if (!this.summary) return;
    const { terminals, shells } = this.summary;

    if (this.dom.terminalsProvenanceNote) {
      this.dom.terminalsProvenanceNote.textContent =
        `Recorded GUI captures: ${terminals.provenance.matrix_captures} & ${terminals.provenance.settings_captures}. Unmeasured rows are explicitly marked unmeasured.`;
    }

    if (this.dom.terminalsDefaultsHost) {
      const rows = terminals.defaults.map((d) =>
        el(
          this.doc,
          "tr",
          {},
          el(this.doc, "td", { textContent: d.version ? `${d.subject} (${d.version})` : d.subject }),
          el(this.doc, "td", {}, makeStatusBadge(this.doc, d.measured ? "pass" : "unmeasured", d.measured ? "measured" : "unmeasured")),
          el(this.doc, "td", { textContent: d.clipboard }),
          el(this.doc, "td", { textContent: d.primary }),
          el(this.doc, "td", { textContent: d.drop }),
          el(this.doc, "td", { textContent: d.setting }),
          el(this.doc, "td", { className: "mono", textContent: d.report_path ?? d.mitigation_link ?? "—" }),
        ),
      );
      this.dom.terminalsDefaultsHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Terminal" }),
              el(this.doc, "th", { textContent: "Evidence" }),
              el(this.doc, "th", { textContent: "Clipboard" }),
              el(this.doc, "th", { textContent: "Middle-click" }),
              el(this.doc, "th", { textContent: "Text drop" }),
              el(this.doc, "th", { textContent: "Filtering setting" }),
              el(this.doc, "th", { textContent: "Report / Mitigation" }),
            ),
          ),
          el(this.doc, "tbody", {}, ...rows),
        ),
      );
    }

    if (this.dom.terminalsComparisonsHost) {
      const allComp = [...terminals.terminal_comparisons, ...terminals.multiplexer_comparisons];
      this.dom.terminalsComparisonsHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Subject & Revision" }),
              el(this.doc, "th", { textContent: "Configuration" }),
              el(this.doc, "th", { textContent: "Bracketed on" }),
              el(this.doc, "th", { textContent: "Bracketed off" }),
              el(this.doc, "th", { textContent: "Report" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...allComp.map((c) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { textContent: `${c.subject} ${c.revision}` }),
                el(this.doc, "td", { textContent: c.configuration }),
                el(this.doc, "td", { textContent: c.bracketed_on }),
                el(this.doc, "td", { textContent: c.bracketed_off }),
                el(this.doc, "td", { className: "mono", textContent: c.report_path ?? "—" }),
              ),
            ),
          ),
        ),
      );
    }

    if (this.dom.terminalsTrialsHost) {
      this.dom.terminalsTrialsHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Subject & Version" }),
              el(this.doc, "th", { textContent: "Test Method" }),
              el(this.doc, "th", { textContent: "Measured Result" }),
              el(this.doc, "th", { textContent: "Denominators (ran/valid)" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...terminals.trials.map((t) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { textContent: `${t.subject} ${t.revision}` }),
                el(this.doc, "td", { textContent: t.configuration }),
                el(this.doc, "td", { textContent: t.rendered_result }),
                el(this.doc, "td", { className: "mono", textContent: t.trials.map(formatTrialRate).join(", ") }),
              ),
            ),
          ),
        ),
      );
    }

    if (this.dom.shellsEditorsHost) {
      this.dom.shellsEditorsHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Editor" }),
              el(this.doc, "th", { textContent: "Configuration" }),
              el(this.doc, "th", { textContent: "Tty and paste handling" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...shells.editors.map((e) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { textContent: `${e.subject} ${e.revision}` }),
                el(this.doc, "td", { textContent: e.configuration }),
                el(this.doc, "td", { textContent: e.settings }),
              ),
            ),
          ),
        ),
      );
    }

    if (this.dom.shellsSignalsHost) {
      this.dom.shellsSignalsHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Pasted character" }),
              el(this.doc, "th", { textContent: "Bash baseline" }),
              el(this.doc, "th", { textContent: "Bash stty noflsh" }),
              el(this.doc, "th", { textContent: "zsh baseline" }),
              el(this.doc, "th", { textContent: "zsh stty noflsh" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...shells.signals.map((s) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { className: "mono", textContent: s.configuration }),
                el(this.doc, "td", { className: "mono", textContent: formatTrialRate(s.results.bash) }),
                el(this.doc, "td", { className: "mono", textContent: formatTrialRate(s.results.bash_noflsh) }),
                el(this.doc, "td", { className: "mono", textContent: formatTrialRate(s.results.zsh) }),
                el(this.doc, "td", { className: "mono", textContent: formatTrialRate(s.results.zsh_noflsh) }),
              ),
            ),
          ),
        ),
      );
    }

    if (this.dom.shellsGuardsHost) {
      this.dom.shellsGuardsHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Guard Configuration" }),
              el(this.doc, "th", { textContent: "Runs per case" }),
              el(this.doc, "th", { textContent: "At the prompt" }),
              el(this.doc, "th", { textContent: "Into cat" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...shells.guards.map((g) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { textContent: g.configuration }),
                el(this.doc, "td", { className: "mono", textContent: String(g.runs) }),
                el(this.doc, "td", { className: "mono", textContent: formatTrialRate(g.prompt) }),
                el(this.doc, "td", { className: "mono", textContent: formatTrialRate(g.cat) }),
              ),
            ),
          ),
        ),
      );
    }

    if (this.dom.shellsTimingHost) {
      this.dom.shellsTimingHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Timing Case" }),
              el(this.doc, "th", { textContent: "Setup" }),
              el(this.doc, "th", { textContent: "Later line ran" }),
              el(this.doc, "th", { textContent: "Denominators (ran/valid)" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...shells.timing.map((tm) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { textContent: tm.case }),
                el(this.doc, "td", { textContent: tm.configuration }),
                el(this.doc, "td", { textContent: tm.rendered_result }),
                el(this.doc, "td", { className: "mono", textContent: tm.trials.map(formatTrialRate).join(", ") }),
              ),
            ),
          ),
        ),
      );
    }
  }

  renderReportsAndProvenance() {
    if (!this.summary) return;
    if (this.dom.reportsTrackerHost) {
      this.dom.reportsTrackerHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Component" }),
              el(this.doc, "th", { textContent: "Status" }),
              el(this.doc, "th", { textContent: "Next Step" }),
              el(this.doc, "th", { textContent: "Report Path" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...this.summary.reports.map((r) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { textContent: r.component }),
                el(this.doc, "td", { textContent: r.status }),
                el(this.doc, "td", { textContent: r.next }),
                el(this.doc, "td", { className: "mono", textContent: r.report_path }),
              ),
            ),
          ),
        ),
      );
    }

    if (this.dom.provenanceSourcesHost) {
      this.dom.provenanceSourcesHost.replaceChildren(
        el(
          this.doc,
          "table",
          { className: "data-table" },
          el(
            this.doc,
            "thead",
            {},
            el(
              this.doc,
              "tr",
              {},
              el(this.doc, "th", { textContent: "Source File" }),
              el(this.doc, "th", { textContent: "Bytes" }),
              el(this.doc, "th", { textContent: "SHA-256" }),
            ),
          ),
          el(
            this.doc,
            "tbody",
            {},
            ...this.summary.generated_from.map((src) =>
              el(
                this.doc,
                "tr",
                {},
                el(this.doc, "td", { className: "mono", textContent: src.path }),
                el(this.doc, "td", { className: "mono", textContent: String(src.bytes) }),
                el(this.doc, "td", { className: "mono", textContent: src.sha256 }),
              ),
            ),
          ),
        ),
      );
    }
  }
}

if (typeof document !== "undefined" && !globalThis.__INTEGRITY_DISABLE_AUTOBOOT__) {
  const app = new PasteExplorerApp();
  app.init();
}
