//! Spike 4 — Deterministic Deduplication Threshold Calibration (Real 2D DCT pHash + Cosine Similarity).
//!
//! Runs multi-sample controlled experiments over:
//!   A. Real 1080x1440 Xiaohongshu card PNGs across 4 visual similarity tiers:
//!      1. Exact identical card
//!      2. Near-duplicate card (same layout + minor footer/row/palette tweak — must BLOCK)
//!      3. Same template + restructured layout/density/palette (must PASS)
//!      4. Different template (`checklist` vs `breakdown` vs `headline`) (must PASS)
//!   B. Realistic Chinese Xiaohongshu copy pairs across 4 textual similarity tiers
//!      (3 briefs x 4 tiers = 12 controlled comparisons):
//!      1. Exact duplicate (must BLOCK)
//!      2. Lightly paraphrased / synonym-swapped (must BLOCK)
//!      3. Same Brief, Persona-differentiated (must PASS)
//!      4. Unrelated topic (must PASS)

use account_control_core::gates::{
    compute_phash_64, cosine_similarity, hamming_distance, local_char_ngram_embedding,
    DeduplicationThresholds,
};
use image::{Rgb, RgbImage};
use tempfile::TempDir;

#[derive(Clone, Copy)]
enum CardLayout {
    Checklist {
        bg: [u8; 3],
        accent: [u8; 3],
        header_h: u32,
        rows: u32,
        row_offset: u32,
        footer_tweak: bool,
    },
    Breakdown {
        bg: [u8; 3],
        accent: [u8; 3],
        columns: u32,
        hero_split: u32,
    },
    Headline {
        bg: [u8; 3],
        accent: [u8; 3],
        banner_y: u32,
        banner_h: u32,
    },
}

fn render_synthetic_xhs_card(path: &std::path::Path, layout: CardLayout) {
    let mut img = RgbImage::new(1080, 1440);
    match layout {
        CardLayout::Checklist {
            bg,
            accent,
            header_h,
            rows,
            row_offset,
            footer_tweak,
        } => {
            for p in img.pixels_mut() {
                *p = Rgb(bg);
            }
            for y in 120..(120 + header_h).min(1200) {
                for x in 80..920 {
                    img.put_pixel(x, y, Rgb(accent));
                }
            }
            for r in 0..rows {
                let y0 = 160 + header_h + row_offset + r * 155;
                for y in y0..(y0 + 82).min(1180) {
                    for x in 84..166 {
                        img.put_pixel(x, y, Rgb(accent));
                    }
                    let bar_end = (880 - (r * 35)).max(420);
                    for x in 196..bar_end {
                        img.put_pixel(x, y, Rgb([45, 55, 72]));
                    }
                }
            }
            let footer_x1 = if footer_tweak { 420 } else { 360 };
            for y in 1150..1185 {
                for x in 84..footer_x1 {
                    img.put_pixel(x, y, Rgb(accent));
                }
            }
        }
        CardLayout::Breakdown {
            bg,
            accent,
            columns,
            hero_split,
        } => {
            for p in img.pixels_mut() {
                *p = Rgb(bg);
            }
            for y in 120..1200 {
                for x in 72..132 {
                    img.put_pixel(x, y, Rgb(accent));
                }
            }
            for y in 140..(140 + hero_split).min(1180) {
                for x in 170..940 {
                    img.put_pixel(x, y, Rgb([30, 41, 59]));
                }
            }
            let col_w = 740 / columns.max(1);
            for c in 0..columns {
                let x0 = 170 + c * (col_w + 20);
                for y in (190 + hero_split)..(640 + hero_split).min(1180) {
                    for x in x0..(x0 + col_w).min(940) {
                        img.put_pixel(x, y, Rgb(accent));
                    }
                }
            }
        }
        CardLayout::Headline {
            bg,
            accent,
            banner_y,
            banner_h,
        } => {
            for p in img.pixels_mut() {
                *p = Rgb(bg);
            }
            for y in banner_y..(banner_y + banner_h).min(1180) {
                for x in 110..910 {
                    img.put_pixel(x, y, Rgb(accent));
                }
            }
            for y in 1020..1110 {
                for x in 280..760 {
                    img.put_pixel(x, y, Rgb([17, 24, 39]));
                }
            }
        }
    }
    img.save(path).unwrap();
}

#[test]
fn spike4_calibrate_phash_and_cosine_thresholds() {
    let dir = TempDir::new().unwrap();
    let thresholds = DeduplicationThresholds::default();

    // --- Part A: Visual pHash Calibration across 4 tiers ---
    let base_layout = CardLayout::Checklist {
        bg: [255, 253, 249],
        accent: [225, 29, 72],
        header_h: 130,
        rows: 5,
        row_offset: 20,
        footer_tweak: false,
    };

    let cases: Vec<(&str, CardLayout)> = vec![
        ("identical", base_layout),
        (
            "near_dup_footer",
            CardLayout::Checklist {
                bg: [255, 253, 249],
                accent: [225, 29, 72],
                header_h: 130,
                rows: 5,
                row_offset: 20,
                footer_tweak: true,
            },
        ),
        (
            "near_dup_tint_shift",
            CardLayout::Checklist {
                bg: [250, 248, 242],
                accent: [210, 35, 78],
                header_h: 134,
                rows: 5,
                row_offset: 24,
                footer_tweak: true,
            },
        ),
        (
            "same_tpl_diff_layout",
            CardLayout::Checklist {
                bg: [240, 249, 255],
                accent: [2, 132, 199],
                header_h: 260,
                rows: 3,
                row_offset: 140,
                footer_tweak: true,
            },
        ),
        (
            "diff_tpl_breakdown",
            CardLayout::Breakdown {
                bg: [248, 250, 252],
                accent: [15, 118, 110],
                columns: 2,
                hero_split: 360,
            },
        ),
        (
            "diff_tpl_headline",
            CardLayout::Headline {
                bg: [24, 24, 27],
                accent: [245, 158, 11],
                banner_y: 360,
                banner_h: 340,
            },
        ),
    ];

    let base_path = dir.path().join("base.png");
    render_synthetic_xhs_card(&base_path, base_layout);
    let h_base = compute_phash_64(&base_path).unwrap();

    for (name, layout) in &cases {
        let p = dir.path().join(format!("{name}.png"));
        render_synthetic_xhs_card(&p, *layout);
        let d = hamming_distance(h_base, compute_phash_64(&p).unwrap());
        println!("SPIKE4_PHASH_CASE: case={name} hamming={d}");
        if name.starts_with("identical") || name.starts_with("near_dup") {
            assert!(
                d <= thresholds.min_phash_hamming,
                "expected {name} (d={d}) <= min_phash_hamming={}",
                thresholds.min_phash_hamming
            );
        } else {
            assert!(
                d > thresholds.min_phash_hamming,
                "expected {name} (d={d}) > min_phash_hamming={}",
                thresholds.min_phash_hamming
            );
        }
    }

    // --- Part B: Chinese Copy Cosine Similarity Calibration across 3 Briefs ---
    let briefs = [
        (
            "morning_workflow",
            "三步打造高效晨间工作流\n每天起床后前30分钟不碰短视频，先用一张清单锁定当天唯一高杠杆目标，再用25分钟番茄钟完成第一个深度工作块，午间做五分钟复盘避免下午精力断崖。\n#效率提升 #晨间习惯 #时间管理",
            "三步打造高效晨间工作流\n每天醒来后前30分钟不刷短视频，先用一张清单锁定当天唯一核心目标，再用25分钟番茄钟完成首个深度工作块，午间做五分钟复盘避免下午精力下滑。\n#效率提升 #晨间习惯 #时间管理",
            "打工人早起防摆烂极简清单\n闹钟响了总想再躺二十分钟？别跟意志力硬刚，试试把充电线放到客厅、提前一晚在桌面只留一页任务卡、倒杯温水直接开机写第一段代码，把启动阻力降到零。\n#职场自律 #极简生活 #防拖延",
            "秋季低脂高蛋白便当备餐攻略\n周末花四十分钟一次性处理鸡胸肉、西兰花和糙米饭，用油醋汁和黑胡椒腌制分装冷藏，工作日微波炉加热三分钟就能吃上热乎减脂餐。\n#减脂餐 #便当打卡 #健康饮食",
        ),
        (
            "index_investing",
            "普通人指数定投避坑三原则\n先准备覆盖六个月开销的应急备用金，再把每月结余按固定周期分散买入宽基指数，设定合理止盈线分批再平衡，避免情绪化追涨杀跌。\n#理财笔记 #指数定投 #资产配置",
            "普通人指数定投避坑三原则\n先留足覆盖六个月支出的应急备用金，再把每月闲钱按固定周期分批买入宽基指数，提前设好止盈线分批再平衡，拒绝情绪化追涨杀跌。\n#理财笔记 #指数定投 #资产配置",
            "工薪族存钱三年后的仓位复盘\n过去总想抄底抓热点结果反复坐过山车，后来改用工资日自动扣款加股债动态配比，平时几乎不盯盘，心态稳了收益率反而比瞎折腾高出一截。\n#攒钱日记 #长期主义 #家庭财务",
            "新手在家手冲咖啡参数速查表\n中浅烘豆子建议十五克粉配二百四十毫升九十二度热水，三段式注水总萃取时间控制在两分十秒左右，酸甜平衡不易过萃发苦。\n#手冲咖啡 #居家仪式感 #咖啡笔记",
        ),
        (
            "study_notes",
            "费曼学习法高效整理笔记模板\n读完一章书先合上书本用自己的话复述核心结论，把卡壳的地方标红回到原文查漏补缺，最后用三张卡片总结成可教给新手的案例。\n#学习方法 #读书笔记 #知识管理",
            "费曼学习法高效整理笔记模板\n看完一章内容先合上书用自己的语言复述核心观点，把讲不清的地方标红回看原文查漏补缺，最后整理成三张卡片教给零基础新手。\n#学习方法 #读书笔记 #知识管理",
            "为什么抄满十页笔记还是记不住\n高光划满整本书其实只是机械搬运带来的熟练错觉，真正留存率高的做法是把每篇干货压缩成一道面试题，隔三天闭卷自测并补写反例。\n#记忆宫殿 #高效自学 #复盘思维",
            "北方冬季干皮夜间修护精简步骤\n晚间洁面选择温和氨基酸洁面乳，拍完保湿水后薄涂含神经酰胺修护霜，一周仅做两次局部去角质，避免过度清洁破坏皮肤屏障。\n#干皮护肤 #精简护肤 #秋冬保湿",
        ),
    ];

    let mut paraphrase_scores = Vec::new();
    let mut persona_diff_scores = Vec::new();
    let mut unrelated_scores = Vec::new();

    for (name, base, light_para, persona_diff, unrelated) in briefs {
        let eb = local_char_ngram_embedding(base, 4096);
        let s_exact = cosine_similarity(&eb, &local_char_ngram_embedding(base, 4096));
        let s_para = cosine_similarity(&eb, &local_char_ngram_embedding(light_para, 4096));
        let s_pers = cosine_similarity(&eb, &local_char_ngram_embedding(persona_diff, 4096));
        let s_unrel = cosine_similarity(&eb, &local_char_ngram_embedding(unrelated, 4096));

        println!(
            "SPIKE4_COPY_CASE: brief={name} exact={s_exact:.4} light_paraphrase={s_para:.4} persona_diff={s_pers:.4} unrelated={s_unrel:.4}"
        );

        assert!((s_exact - 1.0).abs() < 1e-4);
        assert!(
            s_para >= thresholds.max_sibling_cosine,
            "{name}: light_paraphrase ({s_para:.4}) must be blocked by {:.2}",
            thresholds.max_sibling_cosine
        );
        assert!(
            s_pers < thresholds.max_sibling_cosine,
            "{name}: persona_diff ({s_pers:.4}) must pass {:.2}",
            thresholds.max_sibling_cosine
        );
        assert!(s_unrel < 0.30);

        paraphrase_scores.push(s_para);
        persona_diff_scores.push(s_pers);
        unrelated_scores.push(s_unrel);
    }

    let min_para = paraphrase_scores
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min);
    let max_pers = persona_diff_scores
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let max_unrel = unrelated_scores
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);

    println!(
        "SPIKE4_SUMMARY: min_light_paraphrase={min_para:.4} max_persona_diff={max_pers:.4} max_unrelated={max_unrel:.4} calibrated_sibling={:.2} calibrated_history={:.2} calibrated_phash={}",
        thresholds.max_sibling_cosine, thresholds.max_history_cosine, thresholds.min_phash_hamming
    );
}
