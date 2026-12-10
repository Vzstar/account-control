import type {
  AdapterPackStatus,
  BriefStatus,
  ChannelAccountStatus,
  DraftDeliveryStatus,
  EnvironmentPreflightStatus,
  ExecutionBackend,
  PreflightSeverity,
  VariantStatus,
} from '@account-control/shared-types';
import {
  ACCOUNT_STATUS_META,
  ADAPTER_PACK_STATUS_META,
  BRIEF_STATUS_META,
  DELIVERY_STATUS_META,
  EXECUTION_BACKEND_META,
  PREFLIGHT_SEVERITY_META,
  PREFLIGHT_STATUS_META,
  VARIANT_STATUS_META,
  type BadgeTone,
} from '../i18n/labels.js';

export function Badge({
  tone,
  children,
  title,
}: {
  tone: BadgeTone;
  children: React.ReactNode;
  title?: string;
}) {
  return (
    <span className={`badge badge-${tone}`} title={title}>
      {children}
    </span>
  );
}

export function AccountStatusBadge({ status }: { status: ChannelAccountStatus }) {
  const meta = ACCOUNT_STATUS_META[status];
  return <Badge tone={meta.tone}>{meta.label}</Badge>;
}

export function ExecutionBackendBadge({
  backend,
  compact = false,
}: {
  backend: ExecutionBackend;
  compact?: boolean;
}) {
  const meta = EXECUTION_BACKEND_META[backend] ?? EXECUTION_BACKEND_META.builtin_browser;
  return (
    <Badge tone={meta.tone} title={meta.label}>
      {compact ? meta.shortLabel : meta.label}
    </Badge>
  );
}

export function PreflightStatusBadge({
  status,
}: {
  status?: EnvironmentPreflightStatus | null;
}) {
  if (!status) {
    return <Badge tone="slate">未预检</Badge>;
  }
  const meta = PREFLIGHT_STATUS_META[status];
  return <Badge tone={meta.tone}>{meta.label}</Badge>;
}

export function PreflightSeverityBadge({
  severity,
}: {
  severity: PreflightSeverity;
}) {
  const meta = PREFLIGHT_SEVERITY_META[severity];
  return <Badge tone={meta.tone}>{meta.badgeLabel}</Badge>;
}

export function AdapterPackStatusBadge({ status }: { status: AdapterPackStatus }) {
  const meta = ADAPTER_PACK_STATUS_META[status];
  return <Badge tone={meta.tone}>{meta.label}</Badge>;
}

export function BriefStatusBadge({ status }: { status: BriefStatus }) {
  const meta = BRIEF_STATUS_META[status];
  return <Badge tone={meta.tone}>{meta.label}</Badge>;
}

export function VariantStatusBadge({ status }: { status: VariantStatus }) {
  const meta = VARIANT_STATUS_META[status];
  return <Badge tone={meta.tone}>{meta.label}</Badge>;
}

export function DeliveryStatusBadge({ status }: { status: DraftDeliveryStatus }) {
  const meta = DELIVERY_STATUS_META[status];
  return <Badge tone={meta.tone}>{meta.label}</Badge>;
}
