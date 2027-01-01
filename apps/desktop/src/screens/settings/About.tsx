// Settings ▸ About (QT-018, QT-153, IOS-107): the versions, the network and where its data is, and
// updates (PK-03), and the license (UX-SPEC §4.18).
// Help ▸ About keeps U-01's small sheet. Command-line options (D22) are not shown yet. Report a
// problem composes redacted diagnostics (app/supportReport.ts) to share or copy, beside the link to
// where problems are reported.

import { device } from "../../app/device";
import { useId, useLayoutEffect, useState } from "react";
import type { ChosenNetwork, ProjectLinkName } from "../../api/generated/types";
import { isAppError, type Backend } from "../../api/backend";
import { Model, useModel } from "../../onboarding/model";
import { useBackend, useBackupDirectory, useNodeInfo, useSyncStatus } from "../../api/queries";
import { useCompact } from "../../app/layout";
import { supportReport } from "../../app/supportReport";
import { DashButton } from "../../components/basics";
import { CopiedLabel } from "../../components/copy";
import { copyWithToast } from "../../components/toast";
import { useLaunch } from "../../app/App";
import { currentPage } from "../../app/currentPage";
import { ui, useUi } from "../../app/ui";
import { CopyValue, DetailRow } from "../../components/detail";
import { useT } from "../../i18n";
import { pendingText, SettingsCard } from "./parts";
import { UpdatesCard } from "./Updates";
import { Sheet } from "../../components/sheet";
import { ThirdPartyLicensesSheet } from "./ThirdPartyLicenses";
import { SelectMenu } from "../../components/SelectMenu";
import { ActionOnPhone, CompactOnly, RegularOnly, RowIcon } from "../../components/adaptive";
import { usePushedPane } from "../../components/PushedPane";
import { networkName } from "../../network/choice";

/** The sentence with its `{url}` as selectable text and a copy button, wherever a translation puts it. */
export function FailedLink({ url }: { url: string }) {
  const t = useT();
  return <>{t.rich("settings.about.links.failed", { url: <CopyValue value={url} action={t("receive.dash.copyLink")} /> })}</>;
}

/** The URL a failed `open_project_link` names; null for a failure without one. */
export const failedLinkUrl = (e: unknown) => (isAppError(e) && e.data?.kind === "link" ? e.data.url : null);

/** The links, the warning under the issue tracker, and a failed open's link to copy. */
export function ProjectLinksView({ failed, onOpen }: { failed: { url: string | null } | null; onOpen: (link: ProjectLinkName) => void }) {
  const t = useT();
  const hintId = useId();
  return (
    <SettingsCard title={t("settings.about.links.title")} testId="settings-about-links">
      <div className="settings-row">
        <DashButton variant="plainBlue" data-testid="settings-link-issues" aria-describedby={`${hintId}-issues`} onClick={() => onOpen("issues")}>
          {t("settings.about.links.issueTracker")}
        </DashButton>
        <p id={`${hintId}-issues`} className="field-hint settings-hint" data-testid="settings-link-issues-hint">
          {t("settings.about.links.issuesHint")}
        </p>
      </div>
      <div className="settings-row">
        <DashButton variant="plainBlue" data-testid="settings-link-sourceCode" onClick={() => onOpen("sourceCode")}>
          {t("settings.about.links.sourceCode")}
        </DashButton>
      </div>
      <div className="settings-row">
        <DashButton variant="plainBlue" data-testid="settings-link-website" onClick={() => onOpen("website")}>
          {t("settings.about.links.website")}
        </DashButton>
      </div>
      {failed && (
        <p className="form-problem" role="alert" data-testid="settings-link-failed">
          {failed.url === null ? t("onboarding.error.generic") : <FailedLink url={failed.url} />}
        </p>
      )}
    </SettingsCard>
  );
}

/** Opens a project page; only the latest click's failure shows, so an earlier click that fails
 * late can't bring back its alert after a later one worked. */
export class LinkOpener extends Model {
  failed: { url: string | null } | null = null;
  #latest = 0;

  constructor(private readonly api: Pick<Backend, "openProjectLink">) {
    super();
  }

  async open(link: ProjectLinkName) {
    const request = ++this.#latest;
    this.failed = null;
    this.changed();
    try {
      await this.api.openProjectLink(link);
    } catch (e) {
      if (request !== this.#latest) return;
      this.failed = { url: failedLinkUrl(e) };
      this.changed();
    }
  }

  /** Forgets a failure shown (a phone's list it was tapped in has closed). */
  clear() {
    if (this.failed === null) return;
    this.failed = null;
    this.changed();
  }
}

/** Support and the project's pages, opened in the browser by Rust (the renderer has no opener). */
function ProjectLinksCard() {
  const backend = useBackend();
  const [opener] = useState(() => new LinkOpener(backend));
  useModel(opener);
  return <ProjectLinksView failed={opener.failed} onOpen={(link) => void opener.open(link)} />;
}

/** Shows the logs folder. A failed open leaves the folder's path to copy; `path` is null when the
 * folder could not be made either. Only the latest click's failure shows, as `LinkOpener`'s. */
export class LogsFolderOpener extends Model {
  failed: { path: string | null } | null = null;
  #latest = 0;

  constructor(private readonly api: Pick<Backend, "openLogsDirectory">) {
    super();
  }

  async open() {
    const request = ++this.#latest;
    this.failed = null;
    this.changed();
    let failed: { path: string | null } | null;
    try {
      const folder = await this.api.openLogsDirectory();
      failed = folder.opened ? null : { path: folder.path };
    } catch {
      failed = { path: null };
    }
    if (request !== this.#latest || failed === null) return;
    this.failed = failed;
    this.changed();
  }
}

/** What the logs hold and whom to give them to, and a failed open's folder to copy. */
export function LogsFolderNote({ failed }: { failed: { path: string | null } | null }) {
  const t = useT();
  return (
    <>
      <p className="field-hint settings-hint" data-testid="logs-folder-hint">
        {t("settings.about.logs.hint")}
      </p>
      {failed && (
        <p className="form-problem" role="alert" data-testid="logs-folder-failed">
          {failed.path === null ? t("settings.about.logs.failed") : t.rich("settings.about.logs.failedPath", { path: <CopyValue value={failed.path} action={t("settings.about.logs.copyPath")} mono ltr /> })}
        </p>
      )}
    </>
  );
}

function useLogsFolder() {
  const backend = useBackend();
  const [opener] = useState(() => new LogsFolderOpener(backend));
  useModel(opener);
  return opener;
}

/** `refused`: the network whose data wouldn't open, when the app is still on another one; what the node and the
 * sync say is that other one's, so it is left out. */
export function SupportSheet({ onClose, refused = null }: { onClose: () => void; refused?: ChosenNetwork | null }) {
  const t = useT();
  const backend = useBackend();
  const launch = useLaunch();
  const node = useNodeInfo();
  const sync = useSyncStatus().raw;
  const compact = useCompact();
  const logs = useLogsFolder();
  const [links] = useState(() => new LinkOpener(backend));
  useModel(links);
  const [kind, setKind] = useState<"issue" | "feature">("issue");
  const kindId = useId();
  const kindMenu = (
    <SelectMenu
      label={t("settings.about.support.type")}
      labelledBy={`${kindId}-label`}
      value={kind}
      options={[
        { value: "issue", label: t("settings.about.support.issue") },
        { value: "feature", label: t("settings.about.support.feature") },
      ]}
      onChange={setKind}
      testId="contact-support-kind"
      align={compact ? "end" : undefined}
    />
  );
  const [copied, setCopied] = useState(false);
  const canLog = !!device.info.capabilities.supportLog;
  const logAttached = canLog && kind === "issue";
  const reportWith = (log: boolean) => supportReport({
    kind,
    logAttached: log,
    appVersion: launch.buildVersion,
    engineVersion: launch.engineVersion,
    network: refused ?? launch.network.dirName,
    os: device.info.os,
    mobile: device.info.mobile,
    layout: compact ? "compact" : "regular",
    language: t.language.tag,
    userAgent: refused ? null : (node.data?.userAgent ?? null),
    sync: refused ? null : (sync ?? null),
  });
  const report = reportWith(logAttached);
  // A copy is the text alone.
  const copy = async () => setCopied(await copyWithToast(reportWith(false)));
  // A phone hands it to the share sheet; with none (or a computer), it is copied.
  const send = async () => {
    if (!(await device.share({ title: t("settings.about.support.title"), text: report, supportLog: logAttached }))) await copy();
  };
  return (
    <Sheet title={t("settings.about.support.title")} width="small" testId="contact-support" onClose={onClose}>
      <div className="support-intro">
        <p className="sheet-text" data-hidden={logAttached || undefined} data-testid="contact-support-intro">
          {t("settings.about.support.intro")}
        </p>
        {canLog && (
          <p className="sheet-text" data-hidden={!logAttached || undefined} data-testid="contact-support-intro-log">
            {t("settings.about.support.introLog")}
          </p>
        )}
      </div>
      {compact ? (
        // A phone draws the choice as a row of a group; its menu still drops over the sheet.
        <div className="ph-group">
          <div className="ph-item ph-row ph-select-row">
            <span id={`${kindId}-label`} className="ph-item-title">
              {t("settings.about.support.type")}
            </span>
            {kindMenu}
          </div>
        </div>
      ) : (
        <div className="form-field">
          <span id={`${kindId}-label`}>{t("settings.about.support.type")}</span>
          {kindMenu}
        </div>
      )}
      <pre className="license-text" data-testid="contact-support-diagnostics">{report}</pre>
      <div className="sheet-actions">
        {/* A computer keeps log files; the report says where, and this opens the folder. */}
        {device.info.capabilities.fileManager && (
          <DashButton variant="tintedBlue" onClick={() => void logs.open()} data-testid="contact-support-logs">
            {t("settings.about.logs.open")}
          </DashButton>
        )}
        {device.info.capabilities.share ? (
          <DashButton variant="filledBlue" onClick={() => void send()} data-testid="contact-support-share">
            {t("settings.about.support.share")}
          </DashButton>
        ) : (
          <DashButton variant="filledBlue" onClick={() => void copy()} data-testid="contact-support-copy">
            {copied ? <CopiedLabel /> : t("settings.about.support.copy")}
          </DashButton>
        )}
      </div>
      {device.info.capabilities.fileManager && <LogsFolderNote failed={logs.failed} />}
      <DashButton variant="plainBlue" onClick={() => void links.open("issues")} data-testid="contact-support-issues">
        {t("settings.about.support.issues")}
      </DashButton>
      {links.failed && (
        <p className="form-problem" role="alert" data-testid="contact-support-link-failed">
          {links.failed.url === null ? t("onboarding.error.generic") : <FailedLink url={links.failed.url} />}
        </p>
      )}
    </Sheet>
  );
}

/** The release a person names: "0.1.0" or "1.0.0-rc.2", without a build's own suffix
 * ("-dev.57.g1a2b3c4", "+abc"). A version of another shape is shown whole. */
export function releaseVersion(build: string): string {
  const m = /^v?(\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)(?:\.\d+)?)?)(?=$|[-+.])/.exec(build.trim());
  return m ? m[1] : build;
}

/** The build's commit: the one a stamped dev build names (`….g1a2b3c4`), else the renderer's own. */
export function buildCommit(build: string, renderer: string = __DW_COMMIT__): string | null {
  return /\.g([0-9a-f]{7,40})(?=$|[-+.])/.exec(build.trim())?.[1] ?? (renderer || null);
}

/** The whole build, with the renderer's commit where the build string does not name one. */
export function fullBuild(build: string, renderer: string = __DW_COMMIT__): string {
  const commit = buildCommit(build, renderer);
  return commit && !build.includes(commit) ? `${build} (${commit})` : build;
}

/** The version as a phone's row shows it: the release and its commit. */
export function versionWithCommit(build: string, renderer: string = __DW_COMMIT__): string {
  const commit = buildCommit(build, renderer);
  return commit ? `${releaseVersion(build)} · ${commit.slice(0, 9)}` : releaseVersion(build);
}

/** A phone's version row: the release and its commit, and the whole build one tap away, to copy. */
function VersionRow() {
  const t = useT();
  const { buildVersion } = useLaunch();
  const [open, setOpen] = useState(false);
  return (
    <>
      <ActionOnPhone icon="info" tone="gray" variant="tintedGray" data-testid="settings-about-version" label={t("settings.about.version")} value={<bdi dir="ltr">{versionWithCommit(buildVersion)}</bdi>} onClick={() => setOpen(true)}>
        {t("settings.about.version")}
      </ActionOnPhone>
      {open && (
        <Sheet title={t("settings.about.version")} width="small" testId="settings-about-version-sheet" onClose={() => setOpen(false)}>
          <p className="sheet-text settings-about-build" data-testid="settings-about-build">
            <CopyValue value={fullBuild(buildVersion)} action={t("settings.about.copyVersion")} mono ltr />
          </p>
        </Sheet>
      )}
    </>
  );
}

/** Opens every bundled component's license: a row on a phone, a button under the app's own in a window. */
export function ThirdPartyLicensesRow({ onOpen }: { onOpen: () => void }) {
  const t = useT();
  return (
    <ActionOnPhone icon="document" tone="gray" variant="tintedBlue" data-testid="settings-third-party-licenses" onClick={onOpen}>
      {t("settings.about.license.thirdPartyOpen")}
    </ActionOnPhone>
  );
}

/** A phone's licenses: a page pushed over About, in the app's own type (no nested scroll box). */
function Licenses({ open, onBack, onThirdParty }: { open: boolean; onBack: () => void; onThirdParty: () => void }) {
  const t = useT();
  const pane = usePushedPane<HTMLElement>(open, t("settings.about.license.open"), onBack);
  if (!open && !pane.closing) return null;
  return (
    <section ref={pane.ref} className={`licenses-page${pane.className}`} data-testid="settings-licenses" aria-label={t("settings.about.license.open")} {...pane.props}>
      <div className="licenses-text" data-testid="settings-about-license-text">
        {t("settings.about.license.text")
          .split("\n\n")
          .map((para, i) => (
            <p key={i}>{para}</p>
          ))}
      </div>
      <p className="licenses-intro">{t("settings.about.license.thirdParty")}</p>
      <div className="ph-group">
        <ThirdPartyLicensesRow onOpen={onThirdParty} />
      </div>
    </section>
  );
}

export function AboutTab() {
  const t = useT();
  const launch = useLaunch();
  const node = useNodeInfo();
  const backups = useBackupDirectory();
  const [support, setSupport] = useState(false);
  const focusUpdates = useUi((state) => state.focusUpdates);
  useLayoutEffect(() => {
    if (!focusUpdates) return;
    const card = currentPage()?.querySelector<HTMLElement>('[data-testid="settings-updates"]');
    if (card) {
      card.tabIndex = -1;
      card.focus({ preventScroll: true });
      card.scrollIntoView({ block: "center" });
    }
    ui.set({ focusUpdates: false });
  }, [focusUpdates]);
  const [licenses, setLicenses] = useState(false);
  const [thirdParty, setThirdParty] = useState(false);
  const logs = useLogsFolder();
  return (
    <>
      <SettingsCard title={t("settings.about.title")} testId="settings-about">
        {/* A phone names the release and the network as people do, and leaves the build's and the
            engine's details to the version sheet and the report. */}
        <CompactOnly>
          <VersionRow />
          <div className="settings-row choice-row" data-testid="settings-about-network">
            <RowIcon name="globe" tone="green" />
            <span className="choice-row-title">{t("settings.about.network")}</span>
            <span className="choice-row-value">{launch.network.kind === "devnet" ? launch.network.dirName : networkName(launch.network.kind)}</span>
          </div>
        </CompactOnly>
        <RegularOnly>
        <dl className="detail-list settings-details">
          <DetailRow label={t("settings.about.version")} testId="settings-about-version">
            <bdi dir="ltr">{fullBuild(launch.buildVersion)}</bdi>
          </DetailRow>
            <DetailRow label={t("settings.about.engine")} testId="settings-about-engine">
              <bdi dir="ltr">{launch.engineVersion}</bdi>
            </DetailRow>
            <DetailRow label={t("settings.about.network")} testId="settings-about-network">
              {launch.network.dirName}
            </DetailRow>
            <DetailRow label={t("settings.about.userAgent")} testId="settings-about-agent">
              {node.data ? <bdi dir="ltr">{node.data.userAgent}</bdi> : pendingText(node)}
            </DetailRow>
          {device.info.capabilities.fileManager && (
            <>
              <DetailRow label={t("settings.about.dataDir")} testId="settings-about-data-dir">
                {node.data ? <CopyValue value={node.data.dataDir} action={t("settings.about.copyDataDir")} mono ltr /> : pendingText(node)}
              </DetailRow>
              <DetailRow label={t("settings.about.backups")} testId="settings-about-backups">
                {backups.data ? <CopyValue value={backups.data} action={t("settings.about.copyBackups")} mono ltr /> : pendingText(backups)}
              </DetailRow>
            </>
          )}
        </dl>
        </RegularOnly>
      </SettingsCard>
      <RegularOnly>
        <SettingsCard title={t("settings.about.license.title")} testId="settings-about-license">
          <pre className="license-text" tabIndex={0} data-testid="settings-about-license-text">
            {t("settings.about.license.text")}
          </pre>
          <p className="field-hint">{t("settings.about.license.thirdParty")}</p>
          <div className="card-actions">
            <ThirdPartyLicensesRow onOpen={() => setThirdParty(true)} />
          </div>
        </SettingsCard>
      </RegularOnly>
      {device.info.capabilities.selfUpdate && <UpdatesCard />}
      <SettingsCard title={t("settings.about.more")} testId="settings-about-more">
        <div className="card-actions">
          <ActionOnPhone icon="chat" variant="tintedBlue" data-testid="settings-contact-support" onClick={() => setSupport(true)}>
            {t("settings.about.support.open")}
          </ActionOnPhone>
          {device.info.capabilities.fileManager && (
            <ActionOnPhone icon="external" tone="gray" variant="tintedBlue" data-testid="settings-open-logs" onClick={() => void logs.open()}>
              {t("settings.about.logs.open")}
            </ActionOnPhone>
          )}
          <CompactOnly>
            <ActionOnPhone icon="document" tone="gray" variant="tintedBlue" data-testid="settings-about-licenses" onClick={() => setLicenses(true)}>
              {t("settings.about.license.open")}
            </ActionOnPhone>
          </CompactOnly>
        </div>
        {device.info.capabilities.fileManager && <LogsFolderNote failed={logs.failed} />}
      </SettingsCard>
      <CompactOnly>
        <Licenses open={licenses} onBack={() => setLicenses(false)} onThirdParty={() => setThirdParty(true)} />
      </CompactOnly>
      {/* A phone has these in Help & support. */}
      <RegularOnly>
        <ProjectLinksCard />
      </RegularOnly>
      {thirdParty && <ThirdPartyLicensesSheet onClose={() => setThirdParty(false)} />}
      {support && <SupportSheet onClose={() => setSupport(false)} />}
    </>
  );
}
