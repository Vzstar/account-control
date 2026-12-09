import type {
  BriefStatus,
  ChannelAccountStatus,
  DraftDeliveryStatus,
  VariantStatus,
} from '@account-control/shared-types';

type Tone = 'emerald' | 'amber' | 'rose' | 'blue' | 'slate';

export function Badge({
  tone,
  children,
}: {
  tone: Tone;
  children: React.ReactNode;
}) {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}

export function AccountStatusBadge({ status }: { status: ChannelAccountStatus }) {
  switch (status) {
    case 'active':
      return <Badge tone="emerald">active</Badge>;
    case 'pending_auth':
      return <Badge tone="amber">pending_auth</Badge>;
    case 'quarantined':
      return <Badge tone="rose">quarantined</Badge>;
    case 'archived':
      return <Badge tone="slate">archived</Badge>;
  }
}

export function BriefStatusBadge({ status }: { status: BriefStatus }) {
  switch (status) {
    case 'completed':
      return <Badge tone="emerald">completed</Badge>;
    case 'ready_for_review':
      return <Badge tone="blue">ready_for_review</Badge>;
    case 'canonical_review_pending':
      return <Badge tone="amber">canonical_review_pending</Badge>;
    case 'submitted':
    case 'canonical_generating':
    case 'fanning_out':
      return <Badge tone="slate">{status}</Badge>;
    case 'failed':
      return <Badge tone="rose">failed</Badge>;
  }
}

export function VariantStatusBadge({ status }: { status: VariantStatus }) {
  switch (status) {
    case 'approved':
      return <Badge tone="emerald">approved</Badge>;
    case 'human_review_pending':
      return <Badge tone="amber">human_review_pending</Badge>;
    case 'rejected':
      return <Badge tone="rose">rejected</Badge>;
    case 'generating':
    case 'rendering':
    case 'gating':
      return <Badge tone="blue">{status}</Badge>;
  }
}

export function DeliveryStatusBadge({ status }: { status: DraftDeliveryStatus }) {
  switch (status) {
    case 'delivered':
      return <Badge tone="emerald">delivered</Badge>;
    case 'scheduled':
    case 'leased':
    case 'uploading':
    case 'submitting':
      return <Badge tone="blue">{status}</Badge>;
    case 'ambiguous':
      return <Badge tone="amber">ambiguous</Badge>;
    case 'needs_manual_reconciliation':
      return <Badge tone="rose">needs_manual_reconciliation</Badge>;
    case 'failed_permanent':
      return <Badge tone="rose">failed_permanent</Badge>;
  }
}
