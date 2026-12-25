/* Waits for the lock of hold.p. */
FIND Customer WHERE Customer.CustNum = 1 EXCLUSIVE-LOCK.
QUIT.
