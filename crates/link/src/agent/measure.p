DEFINE TEMP-TABLE ttStat NO-UNDO
    FIELD iNum    AS INTEGER
    FIELD iRead   AS INT64 INITIAL ?
    FIELD iCreate AS INT64 INITIAL ?
    FIELD iUpdate AS INT64 INITIAL ?
    FIELD iDelete AS INT64 INITIAL ?
    FIELD iOther  AS INT64 INITIAL ?
    INDEX ixNum IS UNIQUE PRIMARY iNum.

DEFINE TEMP-TABLE ttIdxStat NO-UNDO LIKE ttStat.

/* Every row of a VST or metaschema table, up to the list limit. */
FUNCTION scanTable RETURNS HANDLE (INPUT pcTable AS CHARACTER, OUTPUT phBuf AS HANDLE):
    phBuf = dbBuffer(pcTable).
    IF phBuf = ? THEN RETURN ?.
    RETURN openQuery(phBuf, "").
END FUNCTION.

PROCEDURE loadNames:
    DEFINE VARIABLE hBuf   AS HANDLE NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER NO-UNDO.

    EMPTY TEMP-TABLE ttTab.
    EMPTY TEMP-TABLE ttIdx.
    hBuf = dbBuffer("_File").
    hQuery = openQuery(hBuf, "WHERE _File-Number > 0 AND _File-Number <= " + STRING(giTablesMax)).
    DO WHILE hQuery <> ? AND n < giTablesMax AND nextRecord(hQuery):
        n = n + 1.
        CREATE ttTab.
        ASSIGN ttTab.iNum = vstInt(hBuf, "_File-Number") ttTab.cName = vstText(hBuf, "_File-Name")
               ttTab.iRecid = hBuf:RECID.
    END.
    hQuery = scanTable("_Index", OUTPUT hBuf).
    n = 0.
    DO WHILE hQuery <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        FIND FIRST ttTab WHERE ttTab.iRecid = vstInt(hBuf, "_File-recid") NO-ERROR.
        IF NOT AVAILABLE ttTab THEN NEXT.
        FIND FIRST ttIdx WHERE ttIdx.iNum = vstInt(hBuf, "_Idx-Num") NO-ERROR.
        IF AVAILABLE ttIdx THEN NEXT.
        CREATE ttIdx.
        ASSIGN ttIdx.iNum = vstInt(hBuf, "_Idx-Num") ttIdx.cTable = ttTab.cName
               ttIdx.cName = vstText(hBuf, "_Index-Name").
    END.
END PROCEDURE.

PROCEDURE putActivity:
    DEFINE VARIABLE hBuf AS HANDLE NO-UNDO.

    hBuf = dbBuffer("_ActSummary").
    IF hBuf <> ? THEN hBuf:FIND-FIRST("", NO-LOCK) NO-ERROR.
    RUN sendLine("UPTIME" + gcTab + toNumber(vstInt(hBuf, "_Summary-UpTime"))).
    RUN sendLine("ACT" + gcTab + toNumber(vstInt(hBuf, "_Summary-Commits"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-Undos"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-RecReads"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-RecLock"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-RecWait"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-DbAccesses"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-DbReads"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-DbWrites"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-Chkpts"))
             + gcTab + toNumber(vstInt(hBuf, "_Summary-Flushed"))).
END PROCEDURE.

PROCEDURE putTableStats:
    DEFINE VARIABLE hBuf   AS HANDLE NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER NO-UNDO.

    EMPTY TEMP-TABLE ttStat.
    hQuery = scanTable("_TableStat", OUTPUT hBuf).
    DO WHILE hQuery <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        IF CAN-FIND(ttStat WHERE ttStat.iNum = vstInt(hBuf, "_TableStat-id")) THEN NEXT.
        CREATE ttStat.
        ASSIGN ttStat.iNum = vstInt(hBuf, "_TableStat-id")
               ttStat.iRead = vstInt(hBuf, "_TableStat-read")
               ttStat.iCreate = vstInt(hBuf, "_TableStat-create")
               ttStat.iUpdate = vstInt(hBuf, "_TableStat-update")
               ttStat.iDelete = vstInt(hBuf, "_TableStat-delete")
               ttStat.iOther = vstInt(hBuf, "_TableStat-OsRead").
    END.
    FOR EACH ttTab BY ttTab.cName:
        FIND ttStat WHERE ttStat.iNum = ttTab.iNum NO-ERROR.
        IF NOT AVAILABLE ttStat THEN
            RUN sendLine("TSTAT" + gcTab + toWire(ttTab.cName) + gcTab + "?" + gcTab + "?"
                     + gcTab + "?" + gcTab + "?" + gcTab + "?").
        ELSE
            RUN sendLine("TSTAT" + gcTab + toWire(ttTab.cName) + gcTab + toNumber(ttStat.iRead)
                     + gcTab + toNumber(ttStat.iCreate) + gcTab + toNumber(ttStat.iUpdate)
                     + gcTab + toNumber(ttStat.iDelete) + gcTab + toNumber(ttStat.iOther)).
    END.
END PROCEDURE.

PROCEDURE putIndexStats:
    DEFINE VARIABLE hBuf   AS HANDLE NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER NO-UNDO.

    EMPTY TEMP-TABLE ttIdxStat.
    hQuery = scanTable("_IndexStat", OUTPUT hBuf).
    DO WHILE hQuery <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        IF CAN-FIND(ttIdxStat WHERE ttIdxStat.iNum = vstInt(hBuf, "_IndexStat-id")) THEN NEXT.
        CREATE ttIdxStat.
        ASSIGN ttIdxStat.iNum = vstInt(hBuf, "_IndexStat-id")
               ttIdxStat.iRead = vstInt(hBuf, "_IndexStat-read")
               ttIdxStat.iCreate = vstInt(hBuf, "_IndexStat-create")
               ttIdxStat.iDelete = vstInt(hBuf, "_IndexStat-delete")
               ttIdxStat.iOther = vstInt(hBuf, "_IndexStat-split").
    END.
    FOR EACH ttIdx BY ttIdx.cTable BY ttIdx.cName:
        FIND ttIdxStat WHERE ttIdxStat.iNum = ttIdx.iNum NO-ERROR.
        IF NOT AVAILABLE ttIdxStat THEN
            RUN sendLine("ISTAT" + gcTab + toWire(ttIdx.cTable) + gcTab + toWire(ttIdx.cName)
                     + gcTab + "?" + gcTab + "?" + gcTab + "?" + gcTab + "?").
        ELSE
            RUN sendLine("ISTAT" + gcTab + toWire(ttIdx.cTable) + gcTab + toWire(ttIdx.cName)
                     + gcTab + toNumber(ttIdxStat.iRead) + gcTab + toNumber(ttIdxStat.iCreate)
                     + gcTab + toNumber(ttIdxStat.iDelete) + gcTab + toNumber(ttIdxStat.iOther)).
    END.
END PROCEDURE.

/* "yes" when the last extent of an area is variable, so the area grows. */
FUNCTION areaGrows RETURNS CHARACTER (INPUT piArea AS INT64):
    DEFINE VARIABLE hExtent AS HANDLE NO-UNDO.
    DEFINE VARIABLE hQuery  AS HANDLE NO-UNDO.
    DEFINE VARIABLE iLast   AS INT64  NO-UNDO INITIAL -1.
    DEFINE VARIABLE iSize   AS INT64  NO-UNDO.
    DEFINE VARIABLE n       AS INTEGER NO-UNDO.

    IF piArea = ? THEN RETURN "".
    hExtent = dbBuffer("_AreaExtent").
    IF hExtent = ? OR vstField(hExtent, "_Extent-size") = ? THEN RETURN "".
    hQuery = openQuery(hExtent, "WHERE _Area-number = " + STRING(piArea)).
    DO WHILE hQuery <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        IF vstInt(hExtent, "_Extent-number") > iLast THEN
            ASSIGN iLast = vstInt(hExtent, "_Extent-number")
                   iSize = vstInt(hExtent, "_Extent-size").
    END.
    IF hQuery <> ? THEN DELETE OBJECT hQuery.
    DELETE OBJECT hExtent.
    IF iLast < 0 OR iSize = ? THEN RETURN "".
    RETURN (IF iSize = 0 THEN "yes" ELSE "no").
END FUNCTION.

PROCEDURE putAreas:
    DEFINE VARIABLE hBuf   AS HANDLE NO-UNDO.
    DEFINE VARIABLE hArea  AS HANDLE NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER NO-UNDO.
    DEFINE VARIABLE iBits  AS INT64   NO-UNDO.

    hArea = dbBuffer("_Area").
    hQuery = scanTable("_AreaStatus", OUTPUT hBuf).
    DO WHILE hQuery <> ? AND hArea <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        hArea:FIND-FIRST("WHERE _Area-number = "
                         + STRING(vstInt(hBuf, "_AreaStatus-Areanum")), NO-LOCK) NO-ERROR.
        IF NOT hArea:AVAILABLE THEN NEXT.
        iBits = vstInt(hArea, "_Area-recbits").
        RUN sendLine("AREA" + gcTab + toWire(vstText(hBuf, "_AreaStatus-Areaname"))
                 + gcTab + toNumber(vstInt(hBuf, "_AreaStatus-Areanum"))
                 + gcTab + toNumber(vstInt(hBuf, "_AreaStatus-Totblocks"))
                 + gcTab + toNumber(vstInt(hBuf, "_AreaStatus-Hiwater"))
                 + gcTab + toNumber(vstInt(hArea, "_Area-blocksize"))
                 + gcTab + toNumber(IF iBits = ? THEN ? ELSE INT64(EXP(2, iBits)))
                 + gcTab + toNumber(vstInt(hArea, "_Area-clustersize"))
                 + gcTab + areaGrows(vstInt(hBuf, "_AreaStatus-Areanum"))).
    END.
END PROCEDURE.

PROCEDURE putSizes:
    DEFINE VARIABLE hBuf   AS HANDLE NO-UNDO.
    DEFINE VARIABLE hArea  AS HANDLE NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER NO-UNDO.

    hArea = dbBuffer("_Area").
    hQuery = scanTable("_StorageObject", OUTPUT hBuf).
    DO WHILE hQuery <> ? AND hArea <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        IF vstInt(hBuf, "_Object-type") <> 1 THEN NEXT.
        FIND ttTab WHERE ttTab.iNum = vstInt(hBuf, "_Object-number") NO-ERROR.
        IF NOT AVAILABLE ttTab THEN NEXT.
        hArea:FIND-FIRST("WHERE _Area-number = "
                         + STRING(vstInt(hBuf, "_Area-number")), NO-LOCK) NO-ERROR.
        RUN sendLine("SIZE" + gcTab + toWire(ttTab.cName) + gcTab
                 + toValue(IF hArea:AVAILABLE THEN vstText(hArea, "_Area-name") ELSE ?)
                 + gcTab + "?").
    END.
END PROCEDURE.

FUNCTION transSeconds RETURNS INT64 (INPUT piUser AS INT64):
    DEFINE VARIABLE hBuf   AS HANDLE NO-UNDO.

    hBuf = dbBuffer("_Trans").
    IF hBuf = ? OR piUser = ? THEN RETURN ?.
    hBuf:FIND-FIRST("WHERE _Trans-Usrnum = " + STRING(piUser) + " AND _Trans-State <> ?",
                    NO-LOCK) NO-ERROR.
    IF NOT hBuf:AVAILABLE THEN RETURN ?.
    RETURN vstInt(hBuf, "_Trans-Duration").
END FUNCTION.

PROCEDURE putSessions:
    DEFINE VARIABLE hBuf   AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE    NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER   NO-UNDO.
    DEFINE VARIABLE cWait  AS CHARACTER NO-UNDO.

    hQuery = scanTable("_Connect", OUTPUT hBuf).
    DO WHILE hQuery <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        IF vstInt(hBuf, "_Connect-Usr") = ? THEN NEXT.
        cWait = TRIM(vstText(hBuf, "_Connect-Wait")).
        IF cWait = "" OR cWait = "--" THEN cWait = ?.
        ELSE cWait = cWait + " " + vstText(hBuf, "_Connect-Wait1").
        RUN sendLine("SESSION" + gcTab + toNumber(vstInt(hBuf, "_Connect-Usr"))
                 + gcTab + toWire(vstText(hBuf, "_Connect-Name"))
                 + gcTab + toWire(vstText(hBuf, "_Connect-Type"))
                 + gcTab + toValue(cWait)
                 + gcTab + toNumber(transSeconds(vstInt(hBuf, "_Connect-Usr")))).
    END.
END PROCEDURE.

PROCEDURE putLockWaits:
    DEFINE VARIABLE hBuf   AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hFlags AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hTable AS HANDLE    NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER   NO-UNDO.
    DEFINE VARIABLE i      AS INTEGER   NO-UNDO.
    DEFINE VARIABLE cFlags AS CHARACTER NO-UNDO.

    hQuery = scanTable("_UserLock", OUTPUT hBuf).
    hFlags = vstField(hBuf, "_UserLock-Flags").
    hTable = vstField(hBuf, "_UserLock-Table").
    IF hFlags = ? OR hTable = ? THEN RETURN.
    DO WHILE hQuery <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        DO i = 1 TO hFlags:EXTENT:
            cFlags = hFlags:BUFFER-VALUE(i).
            IF cFlags = ? OR cFlags = "" THEN LEAVE.
            IF INDEX(cFlags, "Q") = 0 THEN NEXT.
            FIND ttTab WHERE ttTab.iNum = INTEGER(hTable:BUFFER-VALUE(i)) NO-ERROR.
            RUN sendLine("LOCK" + gcTab + toWire(IF AVAILABLE ttTab THEN ttTab.cName
                                             ELSE STRING(hTable:BUFFER-VALUE(i)))
                     + gcTab + toWire(vstText(hBuf, "_UserLock-Name"))
                     + gcTab + toWire(TRIM(cFlags))).
        END.
    END.
END PROCEDURE.

PROCEDURE putSequences:
    DEFINE VARIABLE hBuf   AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE    NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER   NO-UNDO.
    DEFINE VARIABLE cName  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE iValue AS INT64     NO-UNDO.

    hQuery = scanTable("_Sequence", OUTPUT hBuf).
    DO WHILE hQuery <> ? AND n < giListMax AND nextRecord(hQuery):
        n = n + 1.
        cName = vstText(hBuf, "_Seq-Name").
        iValue = DYNAMIC-CURRENT-VALUE(cName, LDBNAME(1)) NO-ERROR.
        IF NOT ERROR-STATUS:ERROR AND iValue <> ? THEN
            RUN sendLine("SEQ" + gcTab + toWire(cName) + gcTab + STRING(iValue)).
    END.
END PROCEDURE.

PROCEDURE doMeasure:
    CREATE WIDGET-POOL.
    IF NUM-DBS < 1 THEN DO:
        RUN refuseWith("No database is connected.").
        RETURN.
    END.
    RUN loadNames.
    RUN putActivity.
    RUN putTableStats.
    RUN putIndexStats.
    RUN putAreas.
    RUN putSizes.
    RUN putSessions.
    RUN putLockWaits.
    RUN putSequences.
    RUN sendLine("OK").
END PROCEDURE.
