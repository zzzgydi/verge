//! 生成物：cell-architecture/truth/prices/gen.ts 由 cell-architecture/truth/prices/prices.yaml 推出，不手改；改会员档位与官方细胞频控配额真相改 prices.yaml 后跑 bun cell-architecture/truth/prices/gen.ts

/// 生成一张图片扣的积分（actions.gen.image.unit_credits）
pub const IMAGE_UNIT_CREDITS: u64 = 5;

/// 一档会员的整美元月价：按月付，与按年付折合的每月价
pub struct PlanPrice {
    pub monthly: u32,
    pub annual: u32,
}

pub const PLAN_PLUS: PlanPrice = PlanPrice {
    monthly: 5,
    annual: 4,
};
pub const PLAN_PRO: PlanPrice = PlanPrice {
    monthly: 9,
    annual: 7,
};
pub const PLAN_SUPER: PlanPrice = PlanPrice {
    monthly: 20,
    annual: 16,
};
pub const PLAN_ULTRA: PlanPrice = PlanPrice {
    monthly: 100,
    annual: 80,
};

/// 一美元原价买到的代币
pub const TOKENS_PER_USD: u64 = 70;
/// 自定义充值一笔的下限
pub const CREDIT_MIN_TOKENS: u64 = 70;
/// 自定义充值一笔的上限
pub const CREDIT_MAX_TOKENS: u64 = 1000000;

/// 一笔达到 from 枚代币减百分之几，由低到高
pub const CREDIT_DISCOUNTS: [(u64, u32); 5] = [
    (7001, 6),
    (17500, 10),
    (35000, 14),
    (70000, 18),
    (140000, 22),
];

/// 固定充值档，由低到高
pub struct CreditPack {
    pub id: &'static str,
    pub tokens: u64,
    pub featured: bool,
}

pub const CREDIT_PACKS: [CreditPack; 10] = [
    CreditPack {
        id: "ct-70",
        tokens: 70,
        featured: false,
    },
    CreditPack {
        id: "ct-210",
        tokens: 210,
        featured: false,
    },
    CreditPack {
        id: "ct-350",
        tokens: 350,
        featured: false,
    },
    CreditPack {
        id: "ct-700",
        tokens: 700,
        featured: false,
    },
    CreditPack {
        id: "ct-1400",
        tokens: 1400,
        featured: false,
    },
    CreditPack {
        id: "ct-2100",
        tokens: 2100,
        featured: false,
    },
    CreditPack {
        id: "ct-3500",
        tokens: 3500,
        featured: false,
    },
    CreditPack {
        id: "ct-7000",
        tokens: 7000,
        featured: false,
    },
    CreditPack {
        id: "ct-10500",
        tokens: 10500,
        featured: false,
    },
    CreditPack {
        id: "ct-17500",
        tokens: 17500,
        featured: true,
    },
];
