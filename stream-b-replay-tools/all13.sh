# all13.sh <tag> <tag to compare with>: thirteen replays
T=$1; TAGS="$T" bash $S/next.sh; O=/home/user/wt-bolt/CppSource/OutpostFrontier/oracle; cd /home/user/wt-cells/apps/outpost-frontier; . $S/one.sh; unset Z_SKEW; export Z_LANE=1
x() { rm -rf $S/z/od_$1$T; mkdir -p $S/z/od_$1$T; export RT_OPTIONS=$5 Z_OUT=$S/z/od_$1$T; one od_$1$T $2 $S/z/$3 $4 $T; }
x bp1 basic_play.txt s_new 4000 $S/z/u_ci/PerfOptions.ini; x neb1 nebula_visit.txt s_neb1 4000 $S/z/u_ci/PerfOptions.ini; x sn1 scan_notice.txt s_sn1 4000 $S/z/u_ci/PerfOptions.ini; x ast1 asteroid_shot.txt s_ast1 4000 $S/z/u_ci/PerfOptions.ini
python3 $S/cmpruns.py od_@$2 od_@$T jg1 sp5 sp13 sp3 sp7 la1 o1b o1d dr1 bp1 neb1 sn1 ast1
