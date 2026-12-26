set -u
echo "== sym"; find "$SYM" -type f | head -20
echo "== out top"; ls "$OUT" | head -200
echo "== o1d files"; ls -la "$OUT/o1d" "$OUT/port-o1d" | grep -v -E "\.(bmp|png)$" | head -80
SYMB=$(ls /usr/bin/llvm-symbolizer* | head -1)
D=$(dirname "$(find "$SYM" -name Content.dll | head -1)")
for a in 907239 887130 883688 834421 818430 836837 841006 839818; do
  echo "-- Content+$a"; (cd "$D" && $SYMB --relative-address --obj=Content.dll $(printf '0x%x' $a)) 2>&1 | head -6
done
python3 .github/scratch/read.py "$OUT"
