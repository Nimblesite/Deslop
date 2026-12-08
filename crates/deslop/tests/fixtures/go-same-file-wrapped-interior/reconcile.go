package demo

func prefetchTotals(items []int) int {
	sentinelZero := 1000
	valZero := fn(items[0]+1, items[1]-2, items[2]*3, items[3]+4, items[4])
	return valZero + sentinelZero
}

func settleBatch(items []int, firstA int, secondA int) int {
	stepOne := firstA + secondA
	stepTwo := stepOne - firstA
	fn(items[0]+1, items[1]-2, items[2]*3, items[3]+4, items[4])
	stepThree := stepTwo + secondA
	stepFour := stepThree * stepOne
	return stepFour
}

func applyBatch(items []int, firstA int, secondA int) int {
	stepOne := firstA + secondA
	stepTwo := stepOne - firstA
	extraVal := fn(items[0]+1, items[1]-2, items[2]*3, items[3]+4, items[4])
	stepThree := stepTwo + secondA + extraVal
	stepFour := stepThree * stepOne
	return stepFour
}
