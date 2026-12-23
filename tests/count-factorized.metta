;; Factorized counting preserves ordinary conjunction multiplicity and emits
;; an explicit zero result when no assignment exists.

(foo 1)
(foo 2)
(foo 3)
(bar x)
(bar y)
(baz P)
(baz Q)
(baz R)

(exec 0
  (, (foo $x) (bar $y) (baz $z))
  (O (count-factorized (factorized-count-result $count) $count)))

(exec 1
  (, (missing $x))
  (O (count-factorized (factorized-zero-result $count) $count)))

;; Shared key a contributes 2 * 2 matches and b contributes 1 * 1.
(left a 1)
(left a 2)
(left b 3)
(right a x)
(right a y)
(right b z)
(exec 2
  (, (left $k $v) (right $k $w))
  (O (count-factorized (factorized-join-result $count) $count)))

;; A stored variable can unify with the constant in the query.
(wild $any)
(wild fixed)
(exec 3
  (, (wild fixed))
  (O (count-factorized (factorized-fallback-result $count) $count)))
