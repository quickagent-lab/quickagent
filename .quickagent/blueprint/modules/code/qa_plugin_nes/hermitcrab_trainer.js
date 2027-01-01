export class HermitcrabDd2Stage1Trainer {
  static tags = ["qa-plugin-nes","hermitcrab","hcom1","training-example","checkpoint-format","hnesv301","warm-start","affect-organ","layout-upgrade","pure-vision","nes"];
  static kind = "code-component";
  static domain = "code";
  static anchors = [
    "crates/qa-plugin-nes/examples/hermitcrab_dd2_stage1.rs",
    "crates/qa-plugin-nes/examples/hermitcrab_dd2_stage1.rs::make_layout",
    "crates/qa-plugin-nes/examples/hermitcrab_dd2_stage1.rs::save_brain",
    "crates/qa-plugin-nes/examples/hermitcrab_dd2_stage1.rs::load_brain",
    "crates/qa-plugin-nes/examples/hermitcrab_dd2_stage1.rs::evaluate_episode_on",
    "crates/qa-plugin-nes/examples/hermitcrab_dd2_stage1.rs::main"
  ];
  static rules = [
    "小脑权重文件（.hnes）是自描述的二进制：8 字节魔数 HNESV301 + u32 小端参数个数 + 逐参数 f32 小端数组，由 save_brain 写出、load_brain 读取；魔数或长度不符即视为没有可用检查点。",
    "参数布局由 make_layout 以固定顺序累加偏移（w_vis、b_vis、zone_pos、w_rhy、b_rhy、wq、wk、ml_u/v、mr_u/v、ga_u/v、gb_u/v、gate_base、p8、q8、mix_w、w_mv、b_mv、w_sk、b_sk，total 为总长）；RHY_FEAT=18 时总长 9745 个 f32，w_rhy 前 14 行是自节奏特征、后 4 行是 AffectOrgan「感」特征（calm/boredom/rage/fatigue，写入 rhy[14..17]）；RHY_FEAT=14 的旧布局总长 9489。",
    "load_brain 对长度不等于 L.total 的文件做一次性无缝升级：当 n + 4*D == L.total 时，在 L.w_rhy + 14*D 处插入 4 行 0 初始化的 AffectOrgan 权重，前面与后面的旧参数原样复制；其他未知长度直接返回 None。",
    "热启动按 r5、r4、evolved 三个检查点的顺序取第一个存在的文件；加载后把新增 4 行 AffectOrgan 权重里仍为 0 的项按 rng.gauss()*0.05 重新初始化，避免新输入行恒为 0 而形同关闭；无热启动时全部参数按 gauss*0.12 初始化并设 gate_base=0.50。",
    "训练只吃纯视觉与自节奏特征：brain_forward 的输入是 8 个视觉区域 + 1 个自节奏槽（含 AffectState 的 calm/boredom/rage/fatigue），WRAM 仅用于奖励计算与真实连招的物理时序，不参与神经决策。",
    "evaluate_episode_on 带 record_dir: Option<&Path> 参数（回合开始时创建该目录以落盘回合数据），并在回合内维护 AffectState 与 affect_log 记录影响因子轨迹。",
    "反刷招约束在 evaluate_episode_on 内实现：同一技能连续重复（repeat_streak）时累加 cheese_penalties 并按重复次数扣减 fitness，同时下调该次连招的倍率，越连续重复惩罚越重。"
  ];
  static summary = "qa-plugin-nes 的 crates/qa-plugin-nes/examples/hermitcrab_dd2_stage1.rs 第 1 阶段小脑训练示例：HNESV301 格式的 .hnes 检查点布局与 RHY_FEAT 14→18 无缝升级、热启动时重初始化新增 AffectOrgan 权重、纯视觉+自节奏输入与反刷招适应度，以及 evaluate_episode_on 的影响因子日志与录制目录参数。";
}
