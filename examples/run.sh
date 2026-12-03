#!/usr/bin/env bash
# One-shot run of the full Cage example: covers most scenarios.
#   check -> L7 gamerule -> per-env --env -> build(client/server) -> incremental ->
#   snapshot -> gen -> diff -> migrate dry-run -> registry publish ->
#   full remote distribution chain (push direct + presigned direct + consumer
#   remote resolve build) -> bad-data diagnostics -> inspect -> lsp (stdio
#   diagnostics Language Server)
# Each step prints the real command it runs; any step failing exits immediately
# (set -e); assertions are written into the script.
# Usage: bash examples/run.sh          (after a default cargo build, uses target/debug/cage)
#        CAGE_BIN=/path/to/cage bash examples/run.sh   (use an existing binary)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EX="$ROOT/examples/game-config"
CAGE_BIN="${CAGE_BIN:-}"

if [ -z "$CAGE_BIN" ]; then
  echo "==> 构建 cage 可执行文件"
  cargo build -q --locked --manifest-path "$ROOT/Cargo.toml" --bin cage
  CAGE_BIN="$ROOT/target/debug/cage"
fi

step() { printf '\n============================================================\n==> %s\n============================================================\n' "$*"; }

step "[1/15] cage check examples/game-config   —— L0-L6 全量校验（好数据应通过）"
echo "\$ cage check examples/game-config"
"$CAGE_BIN" check "$EX"

step "[2/15] cage check --level gamerule examples/game-config   —— L7 业务规则（好数据应通过）"
echo "\$ cage check examples/game-config --level gamerule"
"$CAGE_BIN" check "$EX" --level gamerule

step "[3/15] 分环境验证 —— --env dev/test/staging/prod 四套放行、未知环境 exit 2"
for ENV in dev test staging prod; do
  echo "\$ cage check examples/game-config --env $ENV"
  "$CAGE_BIN" check "$EX" --env "$ENV"
done
# Build once per env: the manifest's environment field names the current env;
# the resolved schema feeds schema_hash and the constraints feed the generated
# JSON Schema, so content_hash also differs per env.
ENV_ID=()
for ENV in dev test staging prod; do
  OUT="$("$CAGE_BIN" build "$EX" --profile client --env "$ENV")"
  echo "\$ cage build examples/game-config --profile client --env $ENV"
  echo "$OUT"
  ENV_ID+=("$(python3 - "$EX/build/manifest.json" "$ENV" << 'PYEOF'
import json, sys
m = json.load(open(sys.argv[1]))
print(f"{m.get('environment')}|{m['build_id'][:12]}|{m['content_hash'][:12]}")
PYEOF
)")
done
for i in 0 1 2 3; do echo "  ${ENV_ID[$i]}"; done
for i in 0 1 2 3; do
  case "${ENV_ID[$i]}" in dev\|*|test\|*|staging\|*|prod\|*) ;; *) echo "FAIL: 第 $((i + 1)) 套环境的 manifest 未点名 environment（${ENV_ID[$i]}）" >&2; exit 1 ;; esac
done
ID_UNIQUE="$(printf '%s\n' "${ENV_ID[@]}" | sort -u | wc -l)"
[ "$ID_UNIQUE" -eq 4 ] || { echo "FAIL: 四套环境指纹未互不相同（去重后 $ID_UNIQUE 个）" >&2; exit 1; }
echo "\$ cage check examples/game-config --env qa   # 期望退出码 2"
set +e
ENV_OUT="$("$CAGE_BIN" check "$EX" --env qa 2>&1)"
ENV_CODE=$?
set -e
echo "$ENV_OUT"
[ "$ENV_CODE" -eq 2 ] || { echo "FAIL: 未知环境期望退出码 2，实际 ${ENV_CODE}" >&2; exit 1; }
case "$ENV_OUT" in *"unknown environment 'qa'"*) ;; *) echo "FAIL: 输出未点名 unknown environment" >&2; exit 1 ;; esac
case "$ENV_OUT" in *"declared: dev, prod, staging, test"*) ;; *) echo "FAIL: 声明清单未含四套环境" >&2; exit 1 ;; esac

step "[4/15] cage build --profile client   —— 验证 + 生成全部 14 个 target（6 张表）"
echo "\$ cage build examples/game-config --profile client"
"$CAGE_BIN" build "$EX" --profile client
# Spot-check new-source artifacts: Excel source Quest.json / MsgPack source Shop.json plus proto/msgpack for the new targets
for f in json/Quest.json json/Shop.json msgpack/Shop.msgpack msgpack/Quest.msgpack \
         proto/Quest.proto proto/Shop.proto proto/cage_enums.proto \
         fbs/Item.fbs fbs/Quest.fbs fbs/cage_enums.fbs; do
  test -s "$EX/build/client/$f" || { echo "FAIL: 缺产物 $f" >&2; exit 1; }
done
# Check the Excel meta-row source: Skill.xlsx (marker_rows mode) reaches the artifact -- meta rows do not leak in, tier carries a value
test -s "$EX/build/client/json/Skill.json" || { echo "FAIL: 缺产物 json/Skill.json" >&2; exit 1; }
python3 - "$EX/build/client/json/Skill.json" << 'PYEOF'
import json, sys
text = open(sys.argv[1]).read()
assert "##" not in text, "## meta rows leaked into the built artifact"
data = json.loads(text)
rows = data if isinstance(data, list) else next(iter(data.values()))
nova = next(r for r in rows if r["name"] == "Frost Nova")
assert nova["tier"] == 1, nova
print("Skill.xlsx 元行演示：meta rows 未泄入产物，Frost Nova tier=1")
PYEOF
# Determinism check: after a full rebuild both formats are byte-identical
B1="$(sha256sum "$EX/build/client/msgpack/Item.msgpack" | cut -d' ' -f1)"
B2="$(sha256sum "$EX/build/client/proto/Item.proto" | cut -d' ' -f1)"
B3="$(sha256sum "$EX/build/client/fbs/Item.fbs" | cut -d' ' -f1)"
"$CAGE_BIN" build "$EX" --profile client > /dev/null
A1="$(sha256sum "$EX/build/client/msgpack/Item.msgpack" | cut -d' ' -f1)"
A2="$(sha256sum "$EX/build/client/proto/Item.proto" | cut -d' ' -f1)"
A3="$(sha256sum "$EX/build/client/fbs/Item.fbs" | cut -d' ' -f1)"
if [ "$B1" != "$A1" ] || [ "$B2" != "$A2" ] || [ "$B3" != "$A3" ]; then
  echo "FAIL: 重建后产物字节变化（期望确定性）" >&2; exit 1
fi

step "[5/15] cage build --profile client --incremental   —— 指纹一致 → 跳过重建"
echo "\$ cage build examples/game-config --profile client --incremental"
INC_OUT="$("$CAGE_BIN" build "$EX" --profile client --incremental)"
echo "$INC_OUT"
case "$INC_OUT" in *"up to date"*) ;; *) echo "FAIL: 增量期望 up to date" >&2; exit 1 ;; esac

step "[6/15] cage snapshot --profile client (+ --env prod) + --verify   —— 基线/环境化快照打包与回验"
echo "\$ cage snapshot examples/game-config --profile client"
"$CAGE_BIN" snapshot "$EX" --profile client
SNAP_DIR="$(ls -d "$EX"/build/snapshot/client-*/ | head -1)"
[ -n "$SNAP_DIR" ] || { echo "FAIL: 未生成快照目录" >&2; exit 1; }
echo "\$ cage snapshot <dir> --verify"
"$CAGE_BIN" snapshot "$SNAP_DIR" --verify
echo "\$ cage snapshot examples/game-config --profile client --env prod   —— 环境化出包（目录名带 env 段）"
"$CAGE_BIN" snapshot "$EX" --profile client --env prod
PROD_SNAP_DIR="$(ls -d "$EX"/build/snapshot/client-prod-*/ | head -1)"
[ -n "$PROD_SNAP_DIR" ] || { echo "FAIL: 未生成环境化快照目录" >&2; exit 1; }
echo "\$ cage snapshot <prod-dir> --verify"
"$CAGE_BIN" snapshot "$PROD_SNAP_DIR" --verify

step "[7/15] cage gen --profile client   —— 只生成代码绑定与 JSON Schema（含 proto/fbs 定义）"
echo "\$ cage gen examples/game-config --profile client"
"$CAGE_BIN" gen "$EX" --profile client

step "[8/15] cage diff build build   —— 同一构建前后比对（确定性：全不变）"
echo "\$ cage diff examples/game-config/build examples/game-config/build"
DIFF_OUT="$("$CAGE_BIN" diff "$EX/build" "$EX/build")"
echo "$DIFF_OUT"
case "$DIFF_OUT" in *"0 changed"*) ;; *) echo "FAIL: diff 期望 0 changed" >&2; exit 1 ;; esac

step "[9/15] cage build --profile server   —— 服务端视图（server-only 字段 internal_note 可见，client 视图剔除）"
echo "\$ cage build examples/game-config --profile server"
"$CAGE_BIN" build "$EX" --profile server
# Field-level targets demo: internal_note appears only in the server view
grep -q "internal_note" "$EX/build/server/json/Character.json" \
  || { echo "FAIL: server 视图应含 internal_note" >&2; exit 1; }
if grep -q "internal_note" "$EX/build/client/json/Character.json"; then
  echo "FAIL: client 视图不应含 internal_note" >&2; exit 1
fi

step "[10/15] cage migrate --to 0.2.0   —— 声明式迁移 dry-run（不写盘）"
echo "\$ cage migrate examples/game-config --to 0.2.0"
MIG_OUT="$("$CAGE_BIN" migrate "$EX" --to 0.2.0 2>&1)"
echo "$MIG_OUT"
case "$MIG_OUT" in *"dry run, nothing written"*) ;; *) echo "FAIL: migrate 期望 dry run" >&2; exit 1 ;; esac
case "$MIG_OUT" in *"rename_field"*) ;; *) echo "FAIL: migrate 期望 rename_field 步骤" >&2; exit 1 ;; esac

step "[11/15] cage registry publish + list   —— 版本化自校验资产发布到本地仓库（含环境化出包与 E1801）"
REG_DIR="$(mktemp -d)"
echo "\$ cage registry publish examples/game-config --registry $REG_DIR"
"$CAGE_BIN" registry publish "$EX" --registry "$REG_DIR"
echo "\$ cage registry publish examples/game-config --env prod --registry $REG_DIR   # 同版本换环境 → E1801（一版本一包）"
set +e
ENV_PUB_OUT="$("$CAGE_BIN" registry publish "$EX" --env prod --registry "$REG_DIR" 2>&1)"
ENV_PUB_CODE=$?
set -e
echo "$ENV_PUB_OUT"
[ "$ENV_PUB_CODE" -eq 1 ] || { echo "FAIL: 同版本换环境期望 E1801 退出码 1，实际 ${ENV_PUB_CODE}" >&2; exit 1; }
case "$ENV_PUB_OUT" in *E1801*) ;; *) echo "FAIL: 输出未点名 E1801" >&2; exit 1 ;; esac
echo "\$ cage registry publish examples/game-config --env prod --registry $REG_DIR --version 0.1.0-prod"
"$CAGE_BIN" registry publish "$EX" --env prod --registry "$REG_DIR" --version 0.1.0-prod
echo "\$ cage registry list --registry $REG_DIR"
"$CAGE_BIN" registry list --registry "$REG_DIR"
rm -rf "$REG_DIR"

step "[12/15] 远程分发全链路   —— push 直推 + presigned 直推 + 消费方远端 resolve 构建"
# Local source: the example project's own [registry].path (cage.toml declares reg/)
echo "\$ cage registry publish examples/game-config   # 发布进示例本地注册表（push 源）"
"$CAGE_BIN" registry publish "$EX"
# Static hosting stand-in: python3 starts two local object stores that accept PUT (CI ubuntu ships python3)
SRV_DIR="$(mktemp -d)"
cat > "$SRV_DIR/server.py" << 'PYEOF'
import http.server, os, sys
ROOT = sys.argv[1]
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw): super().__init__(*a, directory=ROOT, **kw)
    def do_PUT(self):
        n = int(self.headers.get('Content-Length', 0))
        body = self.rfile.read(n)
        p = os.path.join(ROOT, self.path.lstrip('/'))
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, 'wb') as f: f.write(body)
        self.send_response(200); self.send_header('Content-Length','0'); self.end_headers()
    def log_message(self, *a): pass
srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
print(srv.server_address[1], flush=True)
srv.serve_forever()
PYEOF
mkdir -p "$SRV_DIR/storeA" "$SRV_DIR/storeB"
nohup python3 "$SRV_DIR/server.py" "$SRV_DIR/storeA" > "$SRV_DIR/portA" 2>&1 &
SRV_PID_A=$!
nohup python3 "$SRV_DIR/server.py" "$SRV_DIR/storeB" > "$SRV_DIR/portB" 2>&1 &
SRV_PID_B=$!
trap 'kill $SRV_PID_A $SRV_PID_B 2>/dev/null || true; rm -rf "$SRV_DIR" || true' EXIT
for i in $(seq 1 50); do [ -s "$SRV_DIR/portA" ] && [ -s "$SRV_DIR/portB" ] && break; sleep 0.1; done
PORT_A="$(cat "$SRV_DIR/portA")"
PORT_B="$(cat "$SRV_DIR/portB")"
echo "(本地对象库 A=http://127.0.0.1:$PORT_A 直推 / B=http://127.0.0.1:$PORT_B presigned)"

# (1) Direct push: anonymous probe + per-file PUT + index merge to finish
echo "\$ cage registry push examples/game-config --registry http://127.0.0.1:$PORT_A"
"$CAGE_BIN" registry push "$EX" --registry "http://127.0.0.1:$PORT_A"
# Re-pushing identical bytes -> idempotent, zero PUTs
PUSH_OUT="$("$CAGE_BIN" registry push "$EX" --registry "http://127.0.0.1:$PORT_A" 2>&1)"
echo "$PUSH_OUT"
case "$PUSH_OUT" in *"identical, no-op"*) ;; *) echo "FAIL: 重推期望 identical no-op" >&2; exit 1 ;; esac

# (2) Presigned direct push: the URL table CI asks object storage for (one uploads entry per file + index GET/PUT pair)
PRESIGN_MAP="$SRV_DIR/presign.json"
ENTRY_VER="$(ls -d "$EX/reg/rpg-demo"/*/ | sed 's:.*/\([^/]*\)/:\1:' | sort -V | tail -1)"
python3 - "$EX/reg" "$PRESIGN_MAP" "$PORT_B" "$ENTRY_VER" << 'PYEOF'
import json, os, sys
reg_root, out_path, port, version = sys.argv[1:5]
uploads = {}
for dp, _, fs in os.walk(os.path.join(reg_root, "rpg-demo", version)):
    for f in fs:
        full = os.path.join(dp, f)
        rel = os.path.relpath(full, reg_root)
        uploads[rel] = f"http://127.0.0.1:{port}/{rel}"
json.dump({"uploads": uploads, "index": {
    "get": f"http://127.0.0.1:{port}/rpg-demo/index.json",
    "put": f"http://127.0.0.1:{port}/rpg-demo/index.json"}}, open(out_path, "w"))
PYEOF
echo "\$ cage registry push examples/game-config --presign-map $PRESIGN_MAP"
"$CAGE_BIN" registry push "$EX" --presign-map "$PRESIGN_MAP"

# (3) Consumer wiring: two projects build from a remote root, A (direct-push bytes) / B (presigned bytes) respectively
CONS_DIR="$(mktemp -d)"
for pair in "consA:$PORT_A" "consB:$PORT_B"; do
  name="${pair%%:*}"; port="${pair##*:}"
  mkdir -p "$CONS_DIR/$name"
  cat > "$CONS_DIR/$name/cage.toml" << EOF
output_dir = "build"
schema_path = "registry:rpg-demo"

[project]
name = "$name"
version = "0.1.0"

[source_roots]
main = "registry:rpg-demo@$ENTRY_VER"

[registry]
path = "http://127.0.0.1:$port"

[profiles.client]
name = "client"

[[profiles.client.targets]]
format = "json"
output_dir = "build/client/json"
file_template = "{table}.json"
EOF
  echo "\$ cage build $CONS_DIR/$name --profile client   # 消费方直连远端根构建（$name ← $port）"
  "$CAGE_BIN" build "$CONS_DIR/$name" --profile client
done
# Consumer artifacts are byte-identical to the publisher (the remote entry is the same bytes built locally)
for t in Item Character Quest Shop Skill Stage; do
  A="$(sha256sum "$EX/build/client/json/$t.json" | cut -d' ' -f1)"
  B="$(sha256sum "$CONS_DIR/consA/build/client/json/$t.json" | cut -d' ' -f1)"
  C="$(sha256sum "$CONS_DIR/consB/build/client/json/$t.json" | cut -d' ' -f1)"
  if [ "$A" != "$B" ] || [ "$A" != "$C" ]; then
    echo "FAIL: $t 消费方产物与发布方不一致" >&2; exit 1
  fi
done
echo "消费方产物与发布方逐字节一致（6 张表 × 2 条分发路）"

kill $SRV_PID_A $SRV_PID_B 2>/dev/null
rm -rf "$SRV_DIR" "$CONS_DIR" "$EX/reg"

step "[13/15] 坏数据诊断   —— L6 E1501 违反 hp<=attack + E1601 越过 power curve + --env prod E1001 缺昵称"
echo "\$ cage check examples/game-config/bad   # 选包强制 L7（[validation] rule_packages）→ 默认级即 E1501 + E1601，退出码 1"
set +e
L6_OUT="$("$CAGE_BIN" check "$EX/bad" 2>&1)"
L6_CODE=$?
set -e
echo "$L6_OUT"
[ "$L6_CODE" -eq 1 ] || { echo "FAIL: L6 坏数据期望退出码 1，实际 ${L6_CODE}" >&2; exit 1; }
case "$L6_OUT" in *E1501*) ;; *) echo "FAIL: 输出未包含 E1501" >&2; exit 1 ;; esac
echo "\$ cage check examples/game-config/bad --level gamerule   # 期望 E1601 + 退出码 1"
set +e
BAD_OUT="$("$CAGE_BIN" check "$EX/bad" --level gamerule 2>&1)"
BAD_CODE=$?
set -e
echo "$BAD_OUT"
[ "$BAD_CODE" -eq 1 ] || { echo "FAIL: 坏数据期望退出码 1，实际 ${BAD_CODE}" >&2; exit 1; }
case "$BAD_OUT" in *E1601*) ;; *) echo "FAIL: 输出未包含 E1601" >&2; exit 1 ;; esac
echo "\$ cage check examples/game-config/bad --env prod   # prod 收紧 nickname 必填 → E1001（选包强制 L7：同跑 E1501 + E1601）"
set +e
PROD_OUT="$("$CAGE_BIN" check "$EX/bad" --env prod 2>&1)"
PROD_CODE=$?
set -e
echo "$PROD_OUT"
[ "$PROD_CODE" -eq 1 ] || { echo "FAIL: prod 坏数据期望退出码 1，实际 ${PROD_CODE}" >&2; exit 1; }
case "$PROD_OUT" in *E1001*) ;; *) echo "FAIL: 输出未包含 E1001" >&2; exit 1 ;; esac

step "[14/15] cage inspect examples/game-config   —— 查看表结构"
echo "\$ cage inspect examples/game-config"
"$CAGE_BIN" inspect "$EX"

step "[15/15] cage lsp   —— stdio 诊断 Language Server（编辑器传输层，手写 JSON-RPC 帧协议）"
# Feed a fixed editor session into stdin: initialize -> initialized -> didOpen ->
# shutdown -> exit; frames come out on stdout and are asserted one by one (clean
# project -> empty panel; bad project -> E1501).
LSP_FRAME() {
  printf 'Content-Length: %d\r\n\r\n%s' "$(printf '%s' "$1" | wc -c)" "$1"
}
LSP_DEMO() {  # LSP_DEMO <project-root> <out-file> <frame>... -- run one session and pretty-print each frame
  local root="$1" out="$2"; shift 2
  {
    for body in "$@"; do LSP_FRAME "$body"; done
  } | "$CAGE_BIN" lsp "$root" > "$out"
  python3 - "$out" << 'PYEOF'
import json, sys
raw = open(sys.argv[1], 'rb').read()
while raw:
    head, raw = raw.split(b'\r\n\r\n', 1)
    n = int([l for l in head.split(b'\r\n') if l.startswith(b'Content-Length')][0].split(b':')[1])
    body, raw = raw[:n], raw[n:]
    print(json.dumps(json.loads(body), ensure_ascii=False, indent=2))
PYEOF
}
echo "\$ cage lsp examples/game-config   # stdin: initialize → didOpen → shutdown → exit"
LSP_SESSION="$(mktemp)"
LSP_DEMO "$EX" "$LSP_SESSION" \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"initializationOptions":{}}}' \
  '{"jsonrpc":"2.0","method":"initialized"}' \
  '{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///editor/schemas/item.yaml"}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"shutdown"}' \
  '{"jsonrpc":"2.0","method":"exit"}'
grep -q '"cage-lsp"' "$LSP_SESSION" || { echo "FAIL: initialize 应答缺 serverInfo cage-lsp" >&2; exit 1; }
grep -q 'textDocument/publishDiagnostics' "$LSP_SESSION" || { echo "FAIL: didOpen 应推 publishDiagnostics" >&2; exit 1; }
grep -q '"diagnostics":\[\]' "$LSP_SESSION" || { echo "FAIL: 干净工程应为空面板" >&2; exit 1; }
rm -f "$LSP_SESSION"
echo "\$ cage lsp examples/game-config/bad   # 坏工程 → 面板带 E1501 + E1601（与 cage check 同一管线）"
LSP_BAD="$(mktemp)"
LSP_DEMO "$EX/bad" "$LSP_BAD" \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///editor/bad.schema.yaml"}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"shutdown"}' \
  '{"jsonrpc":"2.0","method":"exit"}'
grep -q 'E1501' "$LSP_BAD" || { echo "FAIL: 坏工程面板应含 E1501" >&2; exit 1; }
rm -f "$LSP_BAD"

printf '\n全部通过。\n产物目录：examples/game-config/build/{client,server}/{json,csv,msgpack,proto,fbs,cs,py,lua,ts,js,cpp,go,java,jsonschema}\n快照目录：examples/game-config/build/snapshot/\n'
