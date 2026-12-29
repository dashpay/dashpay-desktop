import { DetailRow, CopyValue } from "../../components/detail";
import { DashButton } from "../../components/basics";
import { device } from "../../app/device";
import { useT } from "../../i18n";
import { FilesText, type BackupModel } from "../../settings/files";
import { Done } from "./parts";

/** Where a backup went (`model.done`): called saved only where that is known. A phone that can't tell asks. */
export function BackupOutcome({ model, onClose }: { model: BackupModel; onClose: () => void }) {
  const t = useT();
  if (!model.done) return null;
  return (
    <>
      {model.unsure ? (
        <p className="sheet-text" role="status" data-testid="settings-backup-unsure">{t("settings.backups.backedUpUnsure")}</p>
      ) : (
        <Done text={FilesText.backedUp(model.done.path)} testId="settings-backup-done" />
      )}
      {device.info.capabilities.fileManager && (
        <dl className="detail-list card-l1">
          <DetailRow label={t("settings.backups.file")} testId="settings-backup-path">
            <CopyValue value={model.done.path} action={t("settings.backups.copyBackupPath")} mono />
          </DetailRow>
        </dl>
      )}
      <DashButton
        variant="filledBlue"
        size="large"
        fill
        data-autofocus
        data-testid={model.unsure ? "settings-backup-saved-it" : undefined}
        onClick={() => {
          if (model.unsure) model.savedIt();
          onClose();
        }}
      >
        {model.unsure ? t("settings.backups.savedIt") : t("settings.backups.done")}
      </DashButton>
      {model.unsure && (
        <DashButton variant="tintedBlue" size="large" fill data-testid="settings-backup-again" onClick={() => model.again()}>
          {t("settings.security.tryAgain")}
        </DashButton>
      )}
    </>
  );
}
