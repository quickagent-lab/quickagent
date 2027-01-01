export class HermitcrabHandoffBundle {
  static kind = "code-component";
  static domain = "code";
  static summary = "hermitcrab-relations 的换机移交工具与材料清单（scripts/hermitcrab_relations/handoff.py + docs/hermitcrab-relations/handoff.json + HANDOFF.md + frozen/ 快照）：按分区摘要清单校验训练脚本、权重检查点与冻结底座副本，以非覆盖方式把历史目录所需的材料铺到新目录，并在纯 CPU 侧重放 R16 与独立审计后与已发布指标比对，使换机可复现训练材料而不改写原始实验产物。";
  static tags = ["hermitcrab-relations","python","handoff","manifest","hash-provenance","frozen-snapshot","reproducibility","audit","cli"];
  static anchors = ["scripts/hermitcrab_relations/handoff.py","scripts/hermitcrab_relations/handoff.py::sha","scripts/hermitcrab_relations/handoff.py::verify","scripts/hermitcrab_relations/handoff.py::copy","scripts/hermitcrab_relations/handoff.py::prepare","scripts/hermitcrab_relations/handoff.py::replay","scripts/hermitcrab_relations/handoff.py::main","docs/hermitcrab-relations/handoff.json","docs/hermitcrab-relations/HANDOFF.md","docs/hermitcrab-relations/frozen/scripts/hcom1_clamped_v2.py","docs/hermitcrab-relations/frozen/scripts/train_hcom1_8x8_a100.py","docs/hermitcrab-relations/frozen/scripts/train_reasoning_layer_v3_a100.py","docs/hermitcrab-relations/frozen/scripts/train_vision_hippo_a100.py","docs/hermitcrab-relations/frozen/scripts/train_vision_hippo_v3_a100.py","docs/hermitcrab-relations/frozen/checkpoints/hcom1_text_r5c_v3_dyngate/ref_parity.json"];
  static rules = [
    "handoff.py 的基准目录与清单分区：SRC 为脚本所在目录、ROOT 为仓库根（SRC.parents[1]）、DOC 为 docs/hermitcrab-relations；清单来自 DOC/handoff.json，各分区路径基准不同——artifacts 的键相对 DOC、models 每项用 local 相对 ROOT、dd2 的键相对 ROOT、cache201 的键相对 --cache 传入的 R7 缓存根；新增材料必须按对应分区与基准写键，否则 verify 报缺失或摘要不符。",
    "verify(manifest, cache) 先汇总全部分区的期望 sha256 再逐项比对，文件缺失或摘要不符时把所有问题路径一次性列出并终止；不传 --cache 只校验 Git 侧内容，R7 大型特征缓存必须显式传入 201 机器上的 experiments 目录才纳入校验。",
    "verify 的 R8-R16 交叉核对：逐个读取 r8..r16/fit.json，要求 source 记录的脚本摘要与 scripts/hermitcrab_relations 当前文件一致（行尾或本地改动会触发 'source mismatch'），且目录下 *.pt 摘要集合与 runs[*].sha 集合相等（不符报 'checkpoint set mismatch'），输出报告校验文件数与已拟合检查点数；因此不要原地改写已被 fit.json 记录的训练脚本。",
    "copy(src, dst) 用 'xb' 模式写目标文件（已存在即失败），prepare(out, ...) 以 exist_ok=False 要求输出目录全新：移交流程从不覆盖或改写原始实验产物。",
    "prepare 的历史目录名约定：frozen/ 前缀的 artifacts 按原相对路径复制到输出目录同名位置，models 统一放到 out/frozen/<name>，并固定把 r1.json 与 r1/features.pt 复制成 out/r1/report.json 与 out/r1/features.pt，因为历史脚本硬编码了这些目录名与字节哈希。",
    "prepare 在 --cache 下还原 R7 输入：对 artifacts 中 r7/、r7b/、r7d/ 前缀的条目按 remote 字段以 '/' 切成四段 (_, run, folder, name) 还原目录结构，cache201 条目按缓存根复制；新增 R7 artifact 时 remote 必须保持四段式路径。",
    "replay(out) 以 --prior DOC/r15 --fit DOC/r16 --out out/replay 依次运行 r16_replay.py 与 r16_audit.py，再要求输出 report.json 的 splits 与已发布 r16/report.json 的 splits 完全相等，否则报 'Replay passed internal audit but differs from the published metrics'；这是换机后不依赖训练服务器即可复核最终实验的路径。",
    "main() 的 CLI 纪律：--prepare 与 --replay 互斥、--cache 可选，且 verify 总是先于任何落盘动作执行；复用移交脚本时先跑 verify 再决定是否准备训练目录。",
    "docs/hermitcrab-relations/frozen/scripts 保存 HCOM1 clamped v2、HCOM1 8x8 operator、reasoning layer v3 与 vision hippo 训练脚本的冻结副本，frozen/checkpoints/hcom1_text_r5c_v3_dyngate/ref_parity.json 记录该动态门控底座的参考一致性数据；这些 frozen/ 条目由 prepare 原样复制，并由清单摘要校验。",
  ];
}