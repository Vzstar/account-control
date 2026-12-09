import { XHS_CANVAS } from '@account-control/shared-types';
import { h, type SatoriNode } from '../vnode.js';
import {
  buildCardShell,
  formatPageCounter,
  isDarkColor,
  padIndex,
  withAlpha,
  type TemplateRenderContext,
} from './shared.js';

export function renderHeadlineCard(ctx: TemplateRenderContext): SatoriNode {
  const { card, cardIndex, totalCards, style, image } = ctx;
  const isCover = card.kind === 'cover';
  const badgeLabel = style.badge_text || '焦点洞察';

  if (isCover) {
    const coverBg = style.primary_color;
    const usePhotoBackdrop = Boolean(image);
    const darkSurface = usePhotoBackdrop || isDarkColor(coverBg);
    const fgColor = darkSurface ? '#FFFFFF' : '#111827';
    const subtleFg = darkSurface ? 'rgba(255,255,255,0.82)' : withAlpha('#111827', 0.72);
    const panelBg = darkSurface ? 'rgba(15, 23, 42, 0.56)' : withAlpha(style.accent_color, 0.08);
    const panelBorder = darkSurface ? 'rgba(255,255,255,0.22)' : withAlpha(style.primary_color, 0.14);

    const backgroundOverlay: SatoriNode[] = [];
    if (image) {
      backgroundOverlay.push(
        h('img', {
          src: image.dataUri,
          width: XHS_CANVAS.width,
          height: XHS_CANVAS.height,
          style: {
            position: 'absolute',
            left: 0,
            top: 0,
            width: XHS_CANVAS.width,
            height: XHS_CANVAS.height,
            objectFit: 'cover',
          },
        }),
        h('div', {
          style: {
            position: 'absolute',
            left: 0,
            top: 0,
            width: XHS_CANVAS.width,
            height: XHS_CANVAS.height,
            backgroundImage:
              'linear-gradient(180deg, rgba(15,23,42,0.58) 0%, rgba(15,23,42,0.72) 55%, rgba(15,23,42,0.88) 100%)',
          },
        })
      );
    }

    return buildCardShell({
      backgroundColor: coverBg,
      backgroundOverlay,
      children: [
        h(
          'div',
          {
            style: {
              display: 'flex',
              flexDirection: 'column',
            },
          },
          h(
            'div',
            {
              style: {
                display: 'flex',
                flexDirection: 'row',
                justifyContent: 'space-between',
                alignItems: 'center',
              },
            },
            h(
              'div',
              {
                style: {
                  display: 'flex',
                  paddingTop: 8,
                  paddingBottom: 8,
                  paddingLeft: 18,
                  paddingRight: 18,
                  borderRadius: 6,
                  backgroundColor: style.accent_color,
                  color: '#FFFFFF',
                  fontSize: 22,
                  fontWeight: 700,
                },
              },
              badgeLabel
            ),
            h(
              'div',
              {
                style: {
                  fontSize: 22,
                  fontWeight: 700,
                  color: subtleFg,
                },
              },
              formatPageCounter(cardIndex, totalCards)
            )
          ),
          h(
            'div',
            {
              style: {
                marginTop: 52,
                fontSize: 68,
                fontWeight: 700,
                lineHeight: 1.2,
                color: fgColor,
              },
            },
            card.heading
          ),
          h('div', {
            style: {
              width: 112,
              height: 8,
              borderRadius: 4,
              backgroundColor: style.accent_color,
              marginTop: 28,
            },
          }),
          card.body
            ? h(
                'div',
                {
                  style: {
                    marginTop: 28,
                    fontSize: 29,
                    fontWeight: 400,
                    lineHeight: 1.54,
                    color: subtleFg,
                  },
                },
                card.body
              )
            : null,
          card.bullets.length > 0
            ? h(
                'div',
                {
                  style: {
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 12,
                    marginTop: 32,
                    paddingTop: 22,
                    paddingBottom: 22,
                    paddingLeft: 24,
                    paddingRight: 24,
                    borderRadius: 14,
                    backgroundColor: panelBg,
                    border: `1px solid ${panelBorder}`,
                  },
                },
                ...card.bullets.map((item) =>
                  h(
                    'div',
                    {
                      style: {
                        display: 'flex',
                        flexDirection: 'row',
                        alignItems: 'flex-start',
                        gap: 14,
                      },
                    },
                    h('div', {
                      style: {
                        width: 10,
                        height: 10,
                        borderRadius: 5,
                        backgroundColor: style.accent_color,
                        marginTop: 14,
                        flexShrink: 0,
                      },
                    }),
                    h(
                      'div',
                      {
                        style: {
                          display: 'flex',
                          flex: 1,
                          fontSize: 26,
                          fontWeight: 400,
                          lineHeight: 1.45,
                          color: fgColor,
                        },
                      },
                      item
                    )
                  )
                )
              )
            : null
        ),
        h(
          'div',
          {
            style: {
              display: 'flex',
              flexDirection: 'row',
              justifyContent: 'space-between',
              alignItems: 'center',
              borderTop: `1px solid ${panelBorder}`,
              paddingTop: 18,
            },
          },
          h(
            'div',
            {
              style: {
                fontSize: 22,
                fontWeight: 400,
                color: subtleFg,
              },
            },
            card.footer || '右滑查看核心要点'
          ),
          h(
            'div',
            {
              style: {
                fontSize: 22,
                fontWeight: 700,
                color: style.accent_color,
              },
            },
            'EDITORIAL'
          )
        ),
      ],
    });
  }

  const borderCol = withAlpha(style.primary_color, 0.14);
  const mutedText = withAlpha(style.primary_color, 0.7);

  return buildCardShell({
    backgroundColor: style.background_color,
    children: [
      h(
        'div',
        {
          style: {
            display: 'flex',
            flexDirection: 'column',
          },
        },
        h(
          'div',
          {
            style: {
              display: 'flex',
              flexDirection: 'row',
              justifyContent: 'space-between',
              alignItems: 'flex-end',
              paddingBottom: 16,
              borderBottom: `2px solid ${style.primary_color}`,
            },
          },
          h(
            'div',
            {
              style: {
                fontSize: 56,
                fontWeight: 700,
                lineHeight: 1,
                color: style.accent_color,
              },
            },
            padIndex(cardIndex)
          ),
          h(
            'div',
            {
              style: {
                fontSize: 22,
                fontWeight: 700,
                color: mutedText,
              },
            },
            `${badgeLabel} · ${formatPageCounter(cardIndex, totalCards)}`
          )
        ),
        h(
          'div',
          {
            style: {
              marginTop: 28,
              fontSize: 48,
              fontWeight: 700,
              lineHeight: 1.24,
              color: style.primary_color,
            },
          },
          card.heading
        ),
        image
          ? h(
              'div',
              {
                style: {
                  display: 'flex',
                  width: 872,
                  height: 260,
                  borderRadius: 14,
                  overflow: 'hidden',
                  border: `1px solid ${borderCol}`,
                  marginTop: 22,
                },
              },
              h('img', {
                src: image.dataUri,
                width: 872,
                height: 260,
                style: {
                  width: 872,
                  height: 260,
                  objectFit: 'cover',
                },
              })
            )
          : null,
        card.body
          ? h(
              'div',
              {
                style: {
                  marginTop: 24,
                  fontSize: 28,
                  fontWeight: 400,
                  lineHeight: 1.62,
                  color: style.primary_color,
                },
              },
              card.body
            )
          : null,
        card.bullets.length > 0
          ? h(
              'div',
              {
                style: {
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 14,
                  marginTop: 26,
                  paddingLeft: 22,
                  borderLeft: `5px solid ${style.accent_color}`,
                },
              },
              ...card.bullets.map((bullet) =>
                h(
                  'div',
                  {
                    style: {
                      fontSize: 26,
                      fontWeight: 400,
                      lineHeight: 1.48,
                      color: mutedText,
                    },
                  },
                  bullet
                )
              )
            )
          : null
      ),
      h(
        'div',
        {
          style: {
            display: 'flex',
            flexDirection: 'row',
            justifyContent: 'space-between',
            alignItems: 'center',
            paddingTop: 16,
            marginTop: 18,
            borderTop: `1px solid ${borderCol}`,
          },
        },
        h(
          'div',
          {
            style: {
              fontSize: 21,
              fontWeight: 400,
              color: mutedText,
            },
          },
          card.footer || `${badgeLabel} · 持续更新`
        ),
        h(
          'div',
          {
            style: {
              fontSize: 21,
              fontWeight: 700,
              color: style.primary_color,
            },
          },
          formatPageCounter(cardIndex, totalCards)
        )
      ),
    ],
  });
}
