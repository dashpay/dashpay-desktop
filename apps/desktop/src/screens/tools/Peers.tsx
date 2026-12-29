// Tools ▸ Peers (QT-147, IOS-023): what `peers()` reports, read again on every sync status
// change; a row opens its details; Change peers drops every connection and dials again.
// Disconnect, ban and unban are not built (D9, product scope).

import { useState } from "react";
import { useBackend } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { useCompact } from "../../app/layout";
import { DataList, type PhoneSlot } from "../../components/DataList";
import { DetailRow } from "../../components/detail";
import { EMPTY } from "../../components/emptyStates";
import { EmptyState, LoadingState } from "../../components/history";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { peerRow, PeersModel, type PeerRow } from "../../tools/peers";
import { Outcome, ToolCard, useReloadOnSync } from "./common";

const COLUMNS: [keyof PeerRow, boolean][] = [
  ["address", false],
  ["direction", false],
  ["userAgent", false],
  ["version", true],
  ["height", true],
  ["ping", true],
  ["connectedFor", true],
  ["sent", true],
  ["received", true],
];

/** A phone row: the address over the client, the ping and direction on the right. */
const PHONE: Partial<Record<keyof PeerRow, PhoneSlot>> = { address: "title", userAgent: "subtitle", ping: "trailing", direction: "trailingSub" };

export function PeersTab() {
  const t = useT();
  const b = useBackend();
  const [model] = useState(() => new PeersModel(b));
  useModel(model);
  const [open, setOpen] = useState<string | null>(null);
  useReloadOnSync(() => void model.load());
  const now = Math.floor(b.now().getTime() / 1000);
  const rows = (model.peers ?? []).map((p) => peerRow(p, now));
  const detail = rows.find((r) => r.address === open);
  // A phone opens a row's details in DataList's sheet; the card below is the window's.
  const compact = useCompact();
  return (
    <div className="tool-stack" data-testid="tools-peers">
      <ToolCard
        title={t("tools.peers.title")}
        testId="peers-card"
        repeatsPage
        actions={
          <DashButton variant="tintedBlue" size="small" data-testid="peers-rotate" disabled={model.rotating} onClick={() => void model.rotate()}>
            {model.rotating ? t("tools.peers.rotating") : t("tools.peers.rotate")}
          </DashButton>
        }
      >
        <Outcome ok text={model.notice} testId="peers-notice" />
        <Outcome ok={false} text={model.error} testId="peers-error" />
        {model.peers === null ? (
          !model.error && <LoadingState testId="peers-loading" text={t("tools.peers.loading")} />
        ) : rows.length === 0 ? (
          <EmptyState testId="peers-none" plain art={EMPTY.peers.art} title={EMPTY.peers.title} message={EMPTY.peers.message} />
        ) : (
          <div className="table-card">
            <DataList
              testId="peers-table"
              className="peers-table"
              caption={t("tools.peers.tableCaption")}
              rows={rows}
              rowKey={(r) => r.address}
              rowTestId={(r) => `peer-${r.address}`}
              columns={COLUMNS.map(([key, num]) => ({
                id: key,
                header: t(`tools.peers.columns.${key}`),
                numeric: num,
                phone: PHONE[key],
                cell: (r: PeerRow) =>
                  key === "address" ? (
                    <button type="button" className="table-open mono" aria-expanded={r.address === open} onClick={() => setOpen(r.address === open ? null : r.address)}>
                      <bdi>{r.address}</bdi>
                    </button>
                  ) : (
                    r[key]
                  ),
                phoneCell: key === "address" ? (r: PeerRow) => <bdi className="mono">{r.address}</bdi> : undefined,
              }))}
            />
          </div>
        )}
      </ToolCard>
      {detail && !compact && (
        <ToolCard title={detail.address} testId="peer-detail">
          <dl className="detail-list">
            {COLUMNS.slice(1).map(([key]) => (
              <DetailRow key={key} label={t(`tools.peers.columns.${key}`)}>
                {detail[key]}
              </DetailRow>
            ))}
          </dl>
        </ToolCard>
      )}
      <p className="placeholder-note" data-testid="peers-administration">
        {t("tools.peers.administration")}
      </p>
    </div>
  );
}
