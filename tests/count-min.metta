;; Smoke test for the MM2-Helper-installed threshold count sink.
;; Expected output includes:
;;   (at-least two true)     3 matches, threshold 2
;;   (at-least three true)   3 matches, threshold 3
;;   (at-least four false)   3 matches, threshold 4
;;   (at-least none false)   nothing matches
;;   (grouped a true)        a has 2 matches, threshold 2
;;   (grouped b false)       b has 1 match
;;   (distinct two false)    4 assignments but only one distinct source
;;   (chosen a)              the result drives a later step
;;   (per-node a true)       one exec per candidate, so each output is ground
;;   (per-node b false)      and the query can stop early

(likes abe soda)
(likes ben soda)
(likes cat soda)
(edge a 1)
(edge a 2)
(edge b 1)
(pair k 1)
(pair k 2)
(pair k 3)
(pair k 4)

(exec 0 (, (likes $x soda)) (O (count-min 2 (at-least two $ok) $ok $x)))
(exec 0 (, (likes $x soda)) (O (count-min 3 (at-least three $ok) $ok $x)))
(exec 0 (, (likes $x soda)) (O (count-min 4 (at-least four $ok) $ok $x)))
(exec 0 (, (likes $x tea)) (O (count-min 1 (at-least none $ok) $ok $x)))
(exec 0 (, (edge $node $v)) (O (count-min 2 (grouped $node $ok) $ok $v)))
(exec 0 (, (pair $k $v)) (O (count-min 2 (distinct two $ok) $ok $k)))

(exec 1 (, (grouped $node true)) (, (chosen $node)))

(node a)
(node b)
(exec 2 (, (node $n)) (, (exec 3 (, (edge $n $v)) (O (count-min 2 (per-node $n $ok) $ok $v)))))
