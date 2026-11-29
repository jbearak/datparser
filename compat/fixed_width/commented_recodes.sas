/*-------------------------------------------------------------------------
 | A SYNTHETIC SAS SETUP WHOSE MISSING-VALUE RECODES ARE COMMENTED OUT,
 | AS IN SETUPS THAT LEAVE THEM FOR THE USER TO TURN ON. WRITTEN FOR
 | DATPARSER'S TESTS.
 |------------------------------------------------------------------------*/

PROC FORMAT;
  VALUE agef  97='(97) Refused' 98='(98) DK' 99='(99) Not ascertained' ;
  VALUE yesnof  1='(1) Yes' 2='(2) No' 8='(8) DK' 9='(9) Refused' ;
RUN;

DATA;
INFILE "commented_recodes.dat" LRECL=16;
INPUT ID 1-3 AGE 4-5 Q1 6 Q2 7 Q3 8 INCOME 9-12 KIDS 13-14 NAME $ 15-16;

LABEL ID = "Case identification number"
      AGE = "Age at interview"
      Q1 = "Question one"
      Q2 = "Question two"
      Q3 = "Question three"
      INCOME = "Income in dollars"
      KIDS = "Number of children"
      NAME = "Interviewer initials" ;

FORMAT AGE agef. Q1 yesnof. Q2 yesnof. Q3 yesnof. ;

* USER-DEFINED MISSING VALUES RECODE TO SAS SYSMIS;

/*
IF (AGE = 97 OR AGE = 98 OR AGE = 99) THEN AGE = .;
IF (Q1 = 8 OR Q1 = 9) THEN Q1 = .;
IF (Q2 = 9) THEN Q2 = .;
*/
/* IF Q3 IN (8, 9) THEN Q3 = .; */
* IF INCOME = -1 THEN INCOME = .;
IF (Q2 = 8) THEN Q2 = .;
/* IF KIDS >= 97 THEN KIDS = .; */
* IF NAME = 'zz' THEN NAME = ' ';

RUN;
