import type {
  BriefStatus,
  ChannelAccountStatus,
  DraftDeliveryStatus,
  VariantStatus,
} from '@account-control/shared-types';
import {
  ACCOUNT_STATUS_META,
  BRIEF_STATUS_META,
  DELIVERY_STATUS_META,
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
