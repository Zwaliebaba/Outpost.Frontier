export RT_OPTIONS=$S/z/u_ci/PerfOptions.ini RT_FX=1 Z_ABS=1 Z_SKEW=9999:1
one() { r=$1; sc=$2; u=$3; mx=$4; b=$5; Z_SCRIPT=$O/$sc Z_USER=$u RT_MAX=$mx timeout 1500 $S/hf_$b zz_chain --ignored --nocapture > $S/z/scd_${r}_$b.log 2>&1; echo "$r $b rc $? scd $(grep -c '^SCD' $S/z/scd_${r}_$b.log)"; }
