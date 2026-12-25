# bh.sh <tag>: builds the harness of wt-sweep as hf_<tag>
cd /home/user/wt-sweep; E=$(cargo test --locked --release --no-run --target x86_64-unknown-linux-gnu -p outpost-frontier --test hud_flight </dev/null 2>&1 | tee /tmp/b_fr.log | grep -oE "\(/home/user/t3.*\)" | tr -d '()'); grep -A8 "^error" /tmp/b_fr.log | head -40; [ -n "$E" ] && cp $E $S/hf_$1 && ls -la $S/hf_$1
