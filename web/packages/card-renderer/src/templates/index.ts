import type { TemplateId } from '@account-control/shared-types';
import type { SatoriNode } from '../vnode.js';
import { renderBreakdownCard } from './breakdown.js';
import { renderChecklistCard } from './checklist.js';
import { renderHeadlineCard } from './headline.js';
import type { TemplateRenderContext } from './shared.js';

export type { TemplateRenderContext } from './shared.js';

export function buildCardVNode(
  templateId: TemplateId,
  ctx: TemplateRenderContext
): SatoriNode {
  switch (templateId) {
    case 'checklist':
      return renderChecklistCard(ctx);
    case 'breakdown':
      return renderBreakdownCard(ctx);
    case 'headline':
      return renderHeadlineCard(ctx);
    default: {
      const exhaustiveCheck: never = templateId;
      throw new Error(`Unsupported template_id: ${String(exhaustiveCheck)}`);
    }
  }
}
