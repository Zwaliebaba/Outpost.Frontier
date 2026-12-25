export S=/tmp/claude-0/-home-user-Outpost-Frontier/1cd0edce-aca5-5965-bab2-bc38705043aa/scratchpad O=/home/user/wt-bolt/CppSource/OutpostFrontier/oracle
cd /home/user/wt-o1d/apps/outpost-frontier
. $S/one.sh
unset Z_SKEW; export Z_LANE=1
P=/home/user/wt-o1d/crates/game-app/tests/fixtures/owner_perf_options.ini
r() { local N=$1 SC=$2 US=$3 MX=$4 OP=$5 M; for M in ${TAGS:-nx}; do rm -rf $S/z/od_$N$M; mkdir -p $S/z/od_$N$M; export RT_OPTIONS=$OP Z_OUT=$S/z/od_$N$M; one od_$N$M $SC $S/z/$US $MX $M; done; }
r jg1 jump_gate.txt s_jg1 4000 $S/z/u_ci/PerfOptions.ini
r sp5 point_gate.txt s_sp5 4000 $S/z/point_perf.ini
r sp13 point_hole.txt s_sp13 4000 $S/z/point_perf.ini
r sp3 point_landing.txt s_sp3 4000 $S/z/point_perf.ini
r sp7 point_battle.txt s_sp7 4000 $S/z/point_perf.ini
r la1 mission_launch.txt s_la1 6000 /home/user/wt-o1d/crates/game-app/tests/fixtures/owner_perf_options.ini
r o1b mission_fight.txt u_o1b 6000 $S/z/u_ci/PerfOptions.ini
r o1d mission_pirates.txt u_ci 9000 $S/z/u_ci/PerfOptions.ini
r dr1 mine_rock.txt s_dr1 4000 /home/user/wt-o1d/crates/game-app/tests/fixtures/owner_perf_options.ini
echo ALLDONE
