// 由 cell-ui/scripts/gen-covers.ts 生成，不手改（源：ui/covers 的 prompts.yaml 与 published.json）
//! Party 封面库：图在 R2，选中即以 url 作 cover；分类名取 CCi18N 的 activity.cover.category.<分类>；与 web 的 COVERS 同序同 id。

use super::storage_env::{public_base, public_url};

/// 封面的分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Party,
    Sports,
    Tech,
    Asian,
    Business,
    Women,
    Climate,
    Food,
    Music,
    Outdoor,
    Holiday,
    Art,
}

impl Category {
    /// 分类键的顺序。
    pub const ALL: [Category; 12] = [Category::Party, Category::Sports, Category::Tech, Category::Asian, Category::Business, Category::Women, Category::Climate, Category::Food, Category::Music, Category::Outdoor, Category::Holiday, Category::Art];

    /// 分类 id，即 CCi18N 的段名。
    pub const fn id(self) -> &'static str {
        match self {
            Category::Party => "party",
            Category::Sports => "sports",
            Category::Tech => "tech",
            Category::Asian => "asian",
            Category::Business => "business",
            Category::Women => "women",
            Category::Climate => "climate",
            Category::Food => "food",
            Category::Music => "music",
            Category::Outdoor => "outdoor",
            Category::Holiday => "holiday",
            Category::Art => "art",
        }
    }
}

/// 一张封面：key 与 thumb_key 是两档的目标路径（不带环境段）。
/// 地址在运行时经 storage_env 拼本环境的主机：宿主启动时 install_storage_env，开发构建读 dev 主机（公开主机只登记在 cell-architecture/truth/links 的 r2 端点）。
#[derive(Clone, Copy, Debug)]
pub struct Cover {
    pub id: &'static str,
    pub category: Category,
    pub featured: bool,
    pub key: &'static str,
    pub thumb_key: &'static str,
}

impl Cover {
    /// SIDE 见方的封面，也是选中后写进 Party 的 cover。
    pub fn url(&self) -> String {
        public_url(self.key)
    }

    /// THUMB 见方的小图（选图网格与列表）。
    pub fn thumb(&self) -> String {
        public_url(self.thumb_key)
    }
}

pub const SIDE: u32 = 1440;
pub const THUMB: u32 = 480;

pub static COVERS: [Cover; 120] = [
    Cover { id: "party-disco-palm", category: Category::Party, featured: true, key: "static/brand/covers/party/party-disco-palm.2a0ae83fd922.webp", thumb_key: "static/brand/covers/party/party-disco-palm.w480.e568aa423754.webp" },
    Cover { id: "party-disco-dance", category: Category::Party, featured: false, key: "static/brand/covers/party/party-disco-dance.7876d8d5cb3e.webp", thumb_key: "static/brand/covers/party/party-disco-dance.w480.245e6ca3a291.webp" },
    Cover { id: "party-star-confetti", category: Category::Party, featured: false, key: "static/brand/covers/party/party-star-confetti.85d93528e456.webp", thumb_key: "static/brand/covers/party/party-star-confetti.w480.aa68faaa8c6e.webp" },
    Cover { id: "party-lips-glitter", category: Category::Party, featured: false, key: "static/brand/covers/party/party-lips-glitter.2cbb7ab08f34.webp", thumb_key: "static/brand/covers/party/party-lips-glitter.w480.1d543a35c9c0.webp" },
    Cover { id: "party-coupe-tower", category: Category::Party, featured: false, key: "static/brand/covers/party/party-coupe-tower.7f479d8b30ab.webp", thumb_key: "static/brand/covers/party/party-coupe-tower.w480.fabc9b983e4c.webp" },
    Cover { id: "party-chrome-bubbles", category: Category::Party, featured: false, key: "static/brand/covers/party/party-chrome-bubbles.a6ef0c8f37d3.webp", thumb_key: "static/brand/covers/party/party-chrome-bubbles.w480.7fe9d4fbd419.webp" },
    Cover { id: "party-cherries-night", category: Category::Party, featured: false, key: "static/brand/covers/party/party-cherries-night.a5ece30d5ea5.webp", thumb_key: "static/brand/covers/party/party-cherries-night.w480.567d3f0b6bd3.webp" },
    Cover { id: "party-confetti-cannon", category: Category::Party, featured: false, key: "static/brand/covers/party/party-confetti-cannon.c1324c588e39.webp", thumb_key: "static/brand/covers/party/party-confetti-cannon.w480.96a2ad1f5d32.webp" },
    Cover { id: "party-dancers-spot", category: Category::Party, featured: false, key: "static/brand/covers/party/party-dancers-spot.3e0543409c69.webp", thumb_key: "static/brand/covers/party/party-dancers-spot.w480.742e27d1c7b5.webp" },
    Cover { id: "party-pool-ring", category: Category::Party, featured: true, key: "static/brand/covers/party/party-pool-ring.a189bc1c6d71.webp", thumb_key: "static/brand/covers/party/party-pool-ring.w480.fd59f819ac34.webp" },
    Cover { id: "sports-hoop-sky", category: Category::Sports, featured: true, key: "static/brand/covers/sports/sports-hoop-sky.d82dfb3585fa.webp", thumb_key: "static/brand/covers/sports/sports-hoop-sky.w480.37dcd33258ce.webp" },
    Cover { id: "sports-tennis-clay", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-tennis-clay.8413b329d9ab.webp", thumb_key: "static/brand/covers/sports/sports-tennis-clay.w480.4f95b39cfde9.webp" },
    Cover { id: "sports-runner", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-runner.a1f1737ade38.webp", thumb_key: "static/brand/covers/sports/sports-runner.w480.08ce31c6a2ef.webp" },
    Cover { id: "sports-pool-lanes", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-pool-lanes.f768dfd4ed1a.webp", thumb_key: "static/brand/covers/sports/sports-pool-lanes.w480.824ad645d38c.webp" },
    Cover { id: "sports-soccer-shapes", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-soccer-shapes.adf8f983032b.webp", thumb_key: "static/brand/covers/sports/sports-soccer-shapes.w480.dc18f498e787.webp" },
    Cover { id: "sports-climbing-holds", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-climbing-holds.7347c0936d7b.webp", thumb_key: "static/brand/covers/sports/sports-climbing-holds.w480.22d46ecc1bec.webp" },
    Cover { id: "sports-bike-wheel", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-bike-wheel.96e248363b87.webp", thumb_key: "static/brand/covers/sports/sports-bike-wheel.w480.a3663272ebf0.webp" },
    Cover { id: "sports-golf-macro", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-golf-macro.83a4dffef5bc.webp", thumb_key: "static/brand/covers/sports/sports-golf-macro.w480.2cd7ec179b9a.webp" },
    Cover { id: "sports-boxing-gloves", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-boxing-gloves.68a7e81e5154.webp", thumb_key: "static/brand/covers/sports/sports-boxing-gloves.w480.b049ad482015.webp" },
    Cover { id: "sports-skate-deck", category: Category::Sports, featured: false, key: "static/brand/covers/sports/sports-skate-deck.96cc3d4f334a.webp", thumb_key: "static/brand/covers/sports/sports-skate-deck.w480.608a127a4b5c.webp" },
    Cover { id: "tech-glass-primitives", category: Category::Tech, featured: true, key: "static/brand/covers/tech/tech-glass-primitives.73507f122aec.webp", thumb_key: "static/brand/covers/tech/tech-glass-primitives.w480.6867d50aa372.webp" },
    Cover { id: "tech-grid-maze", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-grid-maze.967f71f17912.webp", thumb_key: "static/brand/covers/tech/tech-grid-maze.w480.016bf0120821.webp" },
    Cover { id: "tech-pixel-cursor", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-pixel-cursor.1233576e9bdc.webp", thumb_key: "static/brand/covers/tech/tech-pixel-cursor.w480.4020798dcbfb.webp" },
    Cover { id: "tech-hands-touch", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-hands-touch.1d6c187ddb6b.webp", thumb_key: "static/brand/covers/tech/tech-hands-touch.w480.6dba91b223cf.webp" },
    Cover { id: "tech-satellite-dish", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-satellite-dish.582e6078fa9a.webp", thumb_key: "static/brand/covers/tech/tech-satellite-dish.w480.5786edad1f03.webp" },
    Cover { id: "tech-floppy-stack", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-floppy-stack.b2771c969a9c.webp", thumb_key: "static/brand/covers/tech/tech-floppy-stack.w480.793544982325.webp" },
    Cover { id: "tech-keycaps", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-keycaps.6f713e6dae03.webp", thumb_key: "static/brand/covers/tech/tech-keycaps.w480.4d85eea23c42.webp" },
    Cover { id: "tech-wire-globe", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-wire-globe.de532f9e650f.webp", thumb_key: "static/brand/covers/tech/tech-wire-globe.w480.a1fc0e312ef9.webp" },
    Cover { id: "tech-server-lights", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-server-lights.6d635d47ae91.webp", thumb_key: "static/brand/covers/tech/tech-server-lights.w480.d322b85ec1e7.webp" },
    Cover { id: "tech-phone-shadow", category: Category::Tech, featured: false, key: "static/brand/covers/tech/tech-phone-shadow.27447725fb60.webp", thumb_key: "static/brand/covers/tech/tech-phone-shadow.w480.2e230cef02ec.webp" },
    Cover { id: "asian-wave", category: Category::Asian, featured: true, key: "static/brand/covers/asian/asian-wave.a6558fc87885.webp", thumb_key: "static/brand/covers/asian/asian-wave.w480.bfa604e9e2cb.webp" },
    Cover { id: "asian-lanterns", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-lanterns.74cdceff84cb.webp", thumb_key: "static/brand/covers/asian/asian-lanterns.w480.7866a688b50f.webp" },
    Cover { id: "asian-koi", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-koi.9a4543b9d4af.webp", thumb_key: "static/brand/covers/asian/asian-koi.w480.e3370fe57453.webp" },
    Cover { id: "asian-bamboo", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-bamboo.44bb7179daed.webp", thumb_key: "static/brand/covers/asian/asian-bamboo.w480.f2c297651536.webp" },
    Cover { id: "asian-temple-dusk", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-temple-dusk.209c6ac3cb58.webp", thumb_key: "static/brand/covers/asian/asian-temple-dusk.w480.09bdfc93078a.webp" },
    Cover { id: "asian-noodles", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-noodles.3599b612d0fa.webp", thumb_key: "static/brand/covers/asian/asian-noodles.w480.ceb81f11f869.webp" },
    Cover { id: "asian-blossom", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-blossom.14c16e19eacd.webp", thumb_key: "static/brand/covers/asian/asian-blossom.w480.44947f605139.webp" },
    Cover { id: "asian-fan", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-fan.28d0d90601a0.webp", thumb_key: "static/brand/covers/asian/asian-fan.w480.aefffedeb593.webp" },
    Cover { id: "asian-matcha", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-matcha.79a081a5ea79.webp", thumb_key: "static/brand/covers/asian/asian-matcha.w480.83207586b9d1.webp" },
    Cover { id: "asian-dimsum", category: Category::Asian, featured: false, key: "static/brand/covers/asian/asian-dimsum.665596907250.webp", thumb_key: "static/brand/covers/asian/asian-dimsum.w480.73ced0477db2.webp" },
    Cover { id: "business-pen-nib", category: Category::Business, featured: true, key: "static/brand/covers/business/business-pen-nib.1ccb61074598.webp", thumb_key: "static/brand/covers/business/business-pen-nib.w480.d91bb245db9c.webp" },
    Cover { id: "business-handshake", category: Category::Business, featured: false, key: "static/brand/covers/business/business-handshake.e8472e6febaa.webp", thumb_key: "static/brand/covers/business/business-handshake.w480.2f4753d26c95.webp" },
    Cover { id: "business-coffee-desk", category: Category::Business, featured: false, key: "static/brand/covers/business/business-coffee-desk.ff62e3582d10.webp", thumb_key: "static/brand/covers/business/business-coffee-desk.w480.efeedd5f6bbf.webp" },
    Cover { id: "business-stairs", category: Category::Business, featured: false, key: "static/brand/covers/business/business-stairs.edea1b7e6049.webp", thumb_key: "static/brand/covers/business/business-stairs.w480.3f6b46e7ca4c.webp" },
    Cover { id: "business-paper-plane", category: Category::Business, featured: false, key: "static/brand/covers/business/business-paper-plane.aa8f19204b93.webp", thumb_key: "static/brand/covers/business/business-paper-plane.w480.2905551f74dd.webp" },
    Cover { id: "business-chess-knight", category: Category::Business, featured: false, key: "static/brand/covers/business/business-chess-knight.6fd3af5c91fd.webp", thumb_key: "static/brand/covers/business/business-chess-knight.w480.c3c43a192ac1.webp" },
    Cover { id: "business-briefcase", category: Category::Business, featured: false, key: "static/brand/covers/business/business-briefcase.2021f447ca01.webp", thumb_key: "static/brand/covers/business/business-briefcase.w480.7e235d24c5ce.webp" },
    Cover { id: "business-network", category: Category::Business, featured: false, key: "static/brand/covers/business/business-network.441349adf6d0.webp", thumb_key: "static/brand/covers/business/business-network.w480.27b0aca6dc33.webp" },
    Cover { id: "business-boardroom", category: Category::Business, featured: false, key: "static/brand/covers/business/business-boardroom.22de40d03c65.webp", thumb_key: "static/brand/covers/business/business-boardroom.w480.151f59081dc3.webp" },
    Cover { id: "business-rocket-desk", category: Category::Business, featured: false, key: "static/brand/covers/business/business-rocket-desk.0fa9df192abc.webp", thumb_key: "static/brand/covers/business/business-rocket-desk.w480.16ee5cd8557d.webp" },
    Cover { id: "women-lips", category: Category::Women, featured: true, key: "static/brand/covers/women/women-lips.7b78eca24f9e.webp", thumb_key: "static/brand/covers/women/women-lips.w480.1d46d1afbd84.webp" },
    Cover { id: "women-flower-profile", category: Category::Women, featured: false, key: "static/brand/covers/women/women-flower-profile.a0f62e932564.webp", thumb_key: "static/brand/covers/women/women-flower-profile.w480.0b95eae5c07c.webp" },
    Cover { id: "women-hand-mirror", category: Category::Women, featured: false, key: "static/brand/covers/women/women-hand-mirror.557a991421e9.webp", thumb_key: "static/brand/covers/women/women-hand-mirror.w480.73ea85a30b9b.webp" },
    Cover { id: "women-pearls", category: Category::Women, featured: false, key: "static/brand/covers/women/women-pearls.bbc9ae967f41.webp", thumb_key: "static/brand/covers/women/women-pearls.w480.0ac8f898948e.webp" },
    Cover { id: "women-cutout-figure", category: Category::Women, featured: false, key: "static/brand/covers/women/women-cutout-figure.bd2e411b4fda.webp", thumb_key: "static/brand/covers/women/women-cutout-figure.w480.5bb1d34acdd0.webp" },
    Cover { id: "women-bouquet-hand", category: Category::Women, featured: false, key: "static/brand/covers/women/women-bouquet-hand.b8ded800083e.webp", thumb_key: "static/brand/covers/women/women-bouquet-hand.w480.1a8cf7cf0706.webp" },
    Cover { id: "women-lipsticks", category: Category::Women, featured: false, key: "static/brand/covers/women/women-lipsticks.702c73440cf0.webp", thumb_key: "static/brand/covers/women/women-lipsticks.w480.4aab78552210.webp" },
    Cover { id: "women-dancer-line", category: Category::Women, featured: false, key: "static/brand/covers/women/women-dancer-line.effee07801e9.webp", thumb_key: "static/brand/covers/women/women-dancer-line.w480.9932eda4afec.webp" },
    Cover { id: "women-hat-ribbon", category: Category::Women, featured: false, key: "static/brand/covers/women/women-hat-ribbon.ff7ede18e1df.webp", thumb_key: "static/brand/covers/women/women-hat-ribbon.w480.66535bfab4aa.webp" },
    Cover { id: "women-sunflower-back", category: Category::Women, featured: false, key: "static/brand/covers/women/women-sunflower-back.e8e8e14e9e1e.webp", thumb_key: "static/brand/covers/women/women-sunflower-back.w480.e2d488811f7a.webp" },
    Cover { id: "climate-ice-cube", category: Category::Climate, featured: true, key: "static/brand/covers/climate/climate-ice-cube.fb4f776c0800.webp", thumb_key: "static/brand/covers/climate/climate-ice-cube.w480.a9f35576a940.webp" },
    Cover { id: "climate-stripes", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-stripes.143f0d93c0cb.webp", thumb_key: "static/brand/covers/climate/climate-stripes.w480.109a65317464.webp" },
    Cover { id: "climate-sprout", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-sprout.d5cd595cc73c.webp", thumb_key: "static/brand/covers/climate/climate-sprout.w480.1c1962c78c36.webp" },
    Cover { id: "climate-turbines", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-turbines.8e585a6c614f.webp", thumb_key: "static/brand/covers/climate/climate-turbines.w480.1a1bd30dc067.webp" },
    Cover { id: "climate-sun-sea", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-sun-sea.c0a631fe1fae.webp", thumb_key: "static/brand/covers/climate/climate-sun-sea.w480.2befa522869c.webp" },
    Cover { id: "climate-seedling-hands", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-seedling-hands.80236f8351e1.webp", thumb_key: "static/brand/covers/climate/climate-seedling-hands.w480.22ba01b45308.webp" },
    Cover { id: "climate-polar-bear", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-polar-bear.6bf763203f76.webp", thumb_key: "static/brand/covers/climate/climate-polar-bear.w480.90a6800a7016.webp" },
    Cover { id: "climate-leaf-macro", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-leaf-macro.e60100aa238d.webp", thumb_key: "static/brand/covers/climate/climate-leaf-macro.w480.ae0bc430ab2e.webp" },
    Cover { id: "climate-forest-aerial", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-forest-aerial.0f0ace754d29.webp", thumb_key: "static/brand/covers/climate/climate-forest-aerial.w480.e9b6a3e9cc05.webp" },
    Cover { id: "climate-rain-cloud", category: Category::Climate, featured: false, key: "static/brand/covers/climate/climate-rain-cloud.b80daf3369c5.webp", thumb_key: "static/brand/covers/climate/climate-rain-cloud.w480.7129afad29a7.webp" },
    Cover { id: "food-citrus", category: Category::Food, featured: true, key: "static/brand/covers/food/food-citrus.34dc4f568935.webp", thumb_key: "static/brand/covers/food/food-citrus.w480.62a3e461a4e6.webp" },
    Cover { id: "food-tomatoes", category: Category::Food, featured: false, key: "static/brand/covers/food/food-tomatoes.216d0919df6c.webp", thumb_key: "static/brand/covers/food/food-tomatoes.w480.5dc839472dcd.webp" },
    Cover { id: "food-pasta-fork", category: Category::Food, featured: false, key: "static/brand/covers/food/food-pasta-fork.d4f00b156cd2.webp", thumb_key: "static/brand/covers/food/food-pasta-fork.w480.959e9ef83e9a.webp" },
    Cover { id: "food-dinner-table", category: Category::Food, featured: false, key: "static/brand/covers/food/food-dinner-table.be3c5b00a6ad.webp", thumb_key: "static/brand/covers/food/food-dinner-table.w480.a18e2364f196.webp" },
    Cover { id: "food-croissant", category: Category::Food, featured: false, key: "static/brand/covers/food/food-croissant.276e2c5bb694.webp", thumb_key: "static/brand/covers/food/food-croissant.w480.655a12cb345e.webp" },
    Cover { id: "food-sushi", category: Category::Food, featured: false, key: "static/brand/covers/food/food-sushi.5f1f83e26bbc.webp", thumb_key: "static/brand/covers/food/food-sushi.w480.4f550df00c5a.webp" },
    Cover { id: "food-cherries", category: Category::Food, featured: false, key: "static/brand/covers/food/food-cherries.ea19a85c50a9.webp", thumb_key: "static/brand/covers/food/food-cherries.w480.88e88615a0d9.webp" },
    Cover { id: "food-wine-cheers", category: Category::Food, featured: false, key: "static/brand/covers/food/food-wine-cheers.d5644127ed4c.webp", thumb_key: "static/brand/covers/food/food-wine-cheers.w480.04274b72e25c.webp" },
    Cover { id: "food-fruit-bowl", category: Category::Food, featured: false, key: "static/brand/covers/food/food-fruit-bowl.5073e4caa7fa.webp", thumb_key: "static/brand/covers/food/food-fruit-bowl.w480.44179a397c7b.webp" },
    Cover { id: "food-coffee-splash", category: Category::Food, featured: false, key: "static/brand/covers/food/food-coffee-splash.b8d94c6489c6.webp", thumb_key: "static/brand/covers/food/food-coffee-splash.w480.4840b27f698a.webp" },
    Cover { id: "music-vinyl", category: Category::Music, featured: true, key: "static/brand/covers/music/music-vinyl.924b3930769a.webp", thumb_key: "static/brand/covers/music/music-vinyl.w480.386a59684ac4.webp" },
    Cover { id: "music-headphones", category: Category::Music, featured: false, key: "static/brand/covers/music/music-headphones.1814cab35424.webp", thumb_key: "static/brand/covers/music/music-headphones.w480.4d4e824ab552.webp" },
    Cover { id: "music-sax", category: Category::Music, featured: false, key: "static/brand/covers/music/music-sax.5101218dcb12.webp", thumb_key: "static/brand/covers/music/music-sax.w480.3110c96e149a.webp" },
    Cover { id: "music-crowd-hands", category: Category::Music, featured: false, key: "static/brand/covers/music/music-crowd-hands.fec1036daa45.webp", thumb_key: "static/brand/covers/music/music-crowd-hands.w480.bfe74962529e.webp" },
    Cover { id: "music-guitar-neck", category: Category::Music, featured: false, key: "static/brand/covers/music/music-guitar-neck.5f8194d63895.webp", thumb_key: "static/brand/covers/music/music-guitar-neck.w480.801241487c5e.webp" },
    Cover { id: "music-piano-keys", category: Category::Music, featured: false, key: "static/brand/covers/music/music-piano-keys.01d5c9b6917c.webp", thumb_key: "static/brand/covers/music/music-piano-keys.w480.9b5565ddf848.webp" },
    Cover { id: "music-boombox", category: Category::Music, featured: false, key: "static/brand/covers/music/music-boombox.a7888606d87d.webp", thumb_key: "static/brand/covers/music/music-boombox.w480.e104ec5ffa81.webp" },
    Cover { id: "music-microphone", category: Category::Music, featured: false, key: "static/brand/covers/music/music-microphone.abb7f57273ee.webp", thumb_key: "static/brand/covers/music/music-microphone.w480.42252c8a8f19.webp" },
    Cover { id: "music-sound-waves", category: Category::Music, featured: false, key: "static/brand/covers/music/music-sound-waves.7435cd966fea.webp", thumb_key: "static/brand/covers/music/music-sound-waves.w480.52b79c64c602.webp" },
    Cover { id: "music-dj-hands", category: Category::Music, featured: false, key: "static/brand/covers/music/music-dj-hands.687768f6de8f.webp", thumb_key: "static/brand/covers/music/music-dj-hands.w480.fc3f54a9a597.webp" },
    Cover { id: "outdoor-tent-stars", category: Category::Outdoor, featured: true, key: "static/brand/covers/outdoor/outdoor-tent-stars.2cdbf9a230e3.webp", thumb_key: "static/brand/covers/outdoor/outdoor-tent-stars.w480.f34edc78d363.webp" },
    Cover { id: "outdoor-mountain-lake", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-mountain-lake.4224bcada8de.webp", thumb_key: "static/brand/covers/outdoor/outdoor-mountain-lake.w480.f2036b1c2a4e.webp" },
    Cover { id: "outdoor-boots", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-boots.0fac2f098614.webp", thumb_key: "static/brand/covers/outdoor/outdoor-boots.w480.1192f46714ea.webp" },
    Cover { id: "outdoor-surfboard", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-surfboard.c3c5921732de.webp", thumb_key: "static/brand/covers/outdoor/outdoor-surfboard.w480.aa518c43f66b.webp" },
    Cover { id: "outdoor-campfire", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-campfire.9ba8248f9dbc.webp", thumb_key: "static/brand/covers/outdoor/outdoor-campfire.w480.6dfc621b7687.webp" },
    Cover { id: "outdoor-bike-field", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-bike-field.1b8dcf5d597f.webp", thumb_key: "static/brand/covers/outdoor/outdoor-bike-field.w480.7748461a57e0.webp" },
    Cover { id: "outdoor-umbrellas", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-umbrellas.bad01eb6c74d.webp", thumb_key: "static/brand/covers/outdoor/outdoor-umbrellas.w480.3f3125aefe1e.webp" },
    Cover { id: "outdoor-kayak", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-kayak.80896c522045.webp", thumb_key: "static/brand/covers/outdoor/outdoor-kayak.w480.becde66f7360.webp" },
    Cover { id: "outdoor-picnic", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-picnic.11fa39d30302.webp", thumb_key: "static/brand/covers/outdoor/outdoor-picnic.w480.862eecaf4974.webp" },
    Cover { id: "outdoor-desert-road", category: Category::Outdoor, featured: false, key: "static/brand/covers/outdoor/outdoor-desert-road.523edf35a6a2.webp", thumb_key: "static/brand/covers/outdoor/outdoor-desert-road.w480.b096179c2ef4.webp" },
    Cover { id: "holiday-pumpkins", category: Category::Holiday, featured: true, key: "static/brand/covers/holiday/holiday-pumpkins.1fbac589bd7f.webp", thumb_key: "static/brand/covers/holiday/holiday-pumpkins.w480.79c9c3a9cb61.webp" },
    Cover { id: "holiday-ornaments", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-ornaments.e3aa70f2287f.webp", thumb_key: "static/brand/covers/holiday/holiday-ornaments.w480.f7cd7bd777ef.webp" },
    Cover { id: "holiday-fireworks", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-fireworks.9bfde8327f36.webp", thumb_key: "static/brand/covers/holiday/holiday-fireworks.w480.de1f116b3b5d.webp" },
    Cover { id: "holiday-gifts", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-gifts.3d0b114dc543.webp", thumb_key: "static/brand/covers/holiday/holiday-gifts.w480.ceaa2422cba4.webp" },
    Cover { id: "holiday-candles", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-candles.066b66268fba.webp", thumb_key: "static/brand/covers/holiday/holiday-candles.w480.c5894aeb8ac8.webp" },
    Cover { id: "holiday-mooncake", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-mooncake.5bc1420a5ed4.webp", thumb_key: "static/brand/covers/holiday/holiday-mooncake.w480.52443e41a2de.webp" },
    Cover { id: "holiday-eggs", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-eggs.74acfeb871dc.webp", thumb_key: "static/brand/covers/holiday/holiday-eggs.w480.e4649432feda.webp" },
    Cover { id: "holiday-snowflakes", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-snowflakes.389c4494a9c0.webp", thumb_key: "static/brand/covers/holiday/holiday-snowflakes.w480.ecaa0ea7bd95.webp" },
    Cover { id: "holiday-champagne-ny", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-champagne-ny.171b056e736b.webp", thumb_key: "static/brand/covers/holiday/holiday-champagne-ny.w480.77c6e2fd1abb.webp" },
    Cover { id: "holiday-hearts", category: Category::Holiday, featured: false, key: "static/brand/covers/holiday/holiday-hearts.d836786ed4fc.webp", thumb_key: "static/brand/covers/holiday/holiday-hearts.w480.52bf38c10468.webp" },
    Cover { id: "art-brushes", category: Category::Art, featured: true, key: "static/brand/covers/art/art-brushes.0f38004cb654.webp", thumb_key: "static/brand/covers/art/art-brushes.w480.185e0cc54c2b.webp" },
    Cover { id: "art-bust-tape", category: Category::Art, featured: false, key: "static/brand/covers/art/art-bust-tape.477b7934d688.webp", thumb_key: "static/brand/covers/art/art-bust-tape.w480.3534445823a8.webp" },
    Cover { id: "art-swatches", category: Category::Art, featured: false, key: "static/brand/covers/art/art-swatches.624f65ac05ce.webp", thumb_key: "static/brand/covers/art/art-swatches.w480.faa6581949d0.webp" },
    Cover { id: "art-gallery-wall", category: Category::Art, featured: false, key: "static/brand/covers/art/art-gallery-wall.5a1bcd0891cb.webp", thumb_key: "static/brand/covers/art/art-gallery-wall.w480.c32b4be18a28.webp" },
    Cover { id: "art-ink-splash", category: Category::Art, featured: false, key: "static/brand/covers/art/art-ink-splash.425d518e29b2.webp", thumb_key: "static/brand/covers/art/art-ink-splash.w480.0fdc156e93d1.webp" },
    Cover { id: "art-vases", category: Category::Art, featured: false, key: "static/brand/covers/art/art-vases.dfb744ac93b3.webp", thumb_key: "static/brand/covers/art/art-vases.w480.45872b3ad27d.webp" },
    Cover { id: "art-clay-hands", category: Category::Art, featured: false, key: "static/brand/covers/art/art-clay-hands.1a0d33238fcb.webp", thumb_key: "static/brand/covers/art/art-clay-hands.w480.247ed4fdd24e.webp" },
    Cover { id: "art-paint-smears", category: Category::Art, featured: false, key: "static/brand/covers/art/art-paint-smears.ee94fb459fde.webp", thumb_key: "static/brand/covers/art/art-paint-smears.w480.d0c989441030.webp" },
    Cover { id: "art-eye-collage", category: Category::Art, featured: false, key: "static/brand/covers/art/art-eye-collage.21563881b626.webp", thumb_key: "static/brand/covers/art/art-eye-collage.w480.07507ca2a6f5.webp" },
    Cover { id: "art-sculpture-shapes", category: Category::Art, featured: false, key: "static/brand/covers/art/art-sculpture-shapes.42849a1a1ff6.webp", thumb_key: "static/brand/covers/art/art-sculpture-shapes.w480.dfdd5d489973.webp" },
];

/// 按 id 取一张。
pub fn by_id(id: &str) -> Option<&'static Cover> {
    COVERS.iter().find(|c| c.id == id)
}

/// 按 1440 档的地址反查一张：只认本环境主机下的键（Party 的 cover 存的是 url）。
pub fn by_url(url: &str) -> Option<&'static Cover> {
    let key = url.strip_prefix(public_base())?.strip_prefix('/')?;
    COVERS.iter().find(|c| c.key == key)
}
